use amp_api::Envelope;
use std::io::{self, ErrorKind};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_MESSAGE: usize = 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "Invalid add-on message")
}

pub struct Reader<R> {
    input: R,
    line: Vec<u8>,
}

impl<R: AsyncBufRead + Unpin> Reader<R> {
    pub fn new(input: R) -> Self {
        Self {
            input,
            line: Vec::new(),
        }
    }

    /// A protocol error terminates the connection. Partial lines survive cancellation.
    pub async fn receive(&mut self) -> io::Result<Envelope> {
        let available = MAX_MESSAGE + 2 - self.line.len();
        let read = (&mut self.input)
            .take(available as u64)
            .read_until(b'\n', &mut self.line)
            .await?;
        if read == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        if self.line.pop() != Some(b'\n') {
            return Err(invalid());
        }
        if self.line.last() == Some(&b'\r') {
            self.line.pop();
        }
        if self.line.len() > MAX_MESSAGE {
            return Err(invalid());
        }
        let frame = serde_json::from_slice(&self.line).map_err(|_| invalid())?;
        self.line.clear();
        Ok(frame)
    }
}

pub async fn send(output: &mut (impl AsyncWrite + Unpin), frame: &Envelope) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(frame).map_err(|_| invalid())?;
    if bytes.len() > MAX_MESSAGE {
        return Err(invalid());
    }
    bytes.push(b'\n');
    output.write_all(&bytes).await?;
    output.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn frames_are_delimited_and_size_limited() {
        let frame = Envelope::Subscribe {
            topics: vec!["player.*".into()],
        };
        let mut bytes = vec![];
        send(&mut bytes, &frame).await.unwrap();
        bytes.insert(bytes.len() - 1, b'\r');
        send(&mut bytes, &frame).await.unwrap();
        let mut reader = Reader::new(bytes.as_slice());
        assert_eq!(reader.receive().await.unwrap(), frame);
        assert_eq!(reader.receive().await.unwrap(), frame);
        assert_eq!(
            reader.receive().await.unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
        for bad in [
            b"log\n".to_vec(),
            b"{}\n".to_vec(),
            vec![b'x'; MAX_MESSAGE * 2],
            bytes[..bytes.len() / 2].to_vec(),
        ] {
            assert!(Reader::new(bad.as_slice()).receive().await.is_err());
        }
        let mut output = vec![];
        assert!(
            send(
                &mut output,
                &Envelope::Subscribe {
                    topics: vec!["a".repeat(MAX_MESSAGE)]
                }
            )
            .await
            .is_err()
        );
        assert!(output.is_empty());
    }
}
