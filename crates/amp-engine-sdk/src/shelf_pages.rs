//! Bounded Bookshelf and Android DJ framing. Each reader reconstructs one normal reply.
use super::*;
use serde_json::json;

pub const NEXT: &str = "_shelf_next";
pub const ENABLE: &str = "_shelf_pages";
const LIMIT: usize = 512 * 1024;
const MAX: usize = 32 * 1024 * 1024;
const PART: usize = 224 * 1024;

pub fn supported(r: &Request) -> bool {
    r.engine.as_str() == "bookshelf" && matches!(r.method.as_str(), "list" | "server_list")
}

pub fn dj_list(r: &Request) -> bool {
    r.engine.as_str() == "playlists" && r.method == "get" && r.params["dj_scope"] == true
}

#[derive(Default)]
pub struct Pages {
    id: u64,
    offset: usize,
    payload: String,
}
impl Pages {
    pub fn start(&mut self, id: u64, data: Vec<u8>) -> Option<Vec<u8>> {
        *self = Self::default();
        if data.len() <= LIMIT {
            return Some(data);
        }
        if data.len() > MAX {
            return None;
        }
        self.id = id;
        self.payload = String::from_utf8(data).ok()?;
        self.page(id, 0)
    }
    pub fn page(&mut self, id: u64, offset: usize) -> Option<Vec<u8>> {
        if self.id != id || self.offset != offset || offset >= self.payload.len() {
            return None;
        }
        let end = self
            .payload
            .floor_char_boundary((offset + PART).min(self.payload.len()));
        let packet = serde_json::to_vec(&Envelope::Reply(Reply {
            id,
            outcome: Outcome::Ok(json!({
                "_shelf_chunk":&self.payload[offset..end],"offset":offset,"size":self.payload.len()
            })),
        }))
        .ok()?;
        self.offset = end;
        if end == self.payload.len() {
            *self = Self::default();
        }
        Some(packet)
    }
}

#[derive(Default)]
pub struct Reader {
    data: String,
    expected: Option<usize>,
}
pub enum Step {
    Next(Request),
    Done(Outcome),
}
impl Reader {
    pub fn accept(&mut self, req: &Request, reply: Reply) -> Option<Step> {
        if req.id != reply.id {
            return None;
        }
        let piece = match &reply.outcome {
            Outcome::Ok(p) if p.get("_shelf_chunk").is_some() => p,
            _ if self.data.is_empty() => return Some(Step::Done(reply.outcome)),
            _ => return None,
        };
        let text = piece["_shelf_chunk"].as_str()?;
        let size = usize::try_from(piece["size"].as_u64()?).ok()?;
        if size > MAX
            || self.expected.is_some_and(|s| s != size)
            || piece["offset"] != self.data.len()
            || text.is_empty()
            || text.len() > PART
            || self.data.len() + text.len() > size
        {
            return None;
        }
        self.expected = Some(size);
        self.data.push_str(text);
        if self.data.len() == size {
            let Envelope::Reply(r) = serde_json::from_str(&self.data).ok()? else {
                return None;
            };
            return (r.id == req.id).then_some(Step::Done(r.outcome));
        }
        Some(Step::Next(Request {
            method: NEXT.into(),
            params: json!({"offset":self.data.len()}),
            ..req.clone()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_shelf_round_trip_and_reject_wrong_offsets() {
        let req = Request {
            id: 44,
            method: "server_list".into(),
            params: json!({}),
            engine: "bookshelf".parse().unwrap(),
            origin: Origin::LocalUi,
        };
        assert!(supported(&req));
        let book = json!({"title":"Long \"title\" 📚".repeat(10),"id":"a".repeat(64)});
        let data = json!({"name":"Office","books":vec![book;3600]});
        round_trip(req, data);
    }

    #[test]
    fn android_dj_large_station_keeps_scope_and_track_order() {
        let mut req = Request {
            id: 45,
            method: "get".into(),
            params: json!({"id":"station", "dj_scope":true}),
            engine: "playlists".parse().unwrap(),
            origin: Origin::Addon {
                id: "dj".parse().unwrap(),
            },
        };
        assert!(dj_list(&req));
        req.params["dj_scope"] = json!(false);
        assert!(!dj_list(&req));
        req.params["dj_scope"] = json!(true);
        let source = "a".repeat(64);
        let ids: Vec<_> = (0..9549)
            .map(|i| format!("server:{source}:{i:016x}"))
            .collect();
        round_trip(
            req,
            json!({"song_ids":ids, "dj_scope":"home", "playlist":{"kind":"smart"}}),
        );
    }

    fn round_trip(req: Request, data: Value) {
        let wire = serde_json::to_vec(&Envelope::Reply(Reply {
            id: req.id,
            outcome: Outcome::Ok(data.clone()),
        }))
        .unwrap();
        assert!(wire.len() > LIMIT);
        let mut pages = Pages::default();
        let mut reader = Reader::default();
        let mut chunk = pages.start(req.id, wire).unwrap();
        assert!(pages.page(req.id, 0).is_none());
        assert!(pages.page(req.id + 1, PART).is_none());
        loop {
            assert!(chunk.len() <= LIMIT);
            let Envelope::Reply(r) = serde_json::from_slice(&chunk).unwrap() else {
                panic!()
            };
            match reader.accept(&req, r).unwrap() {
                Step::Next(r) => {
                    chunk = pages
                        .page(r.id, r.params["offset"].as_u64().unwrap() as usize)
                        .unwrap()
                }
                Step::Done(o) => {
                    assert_eq!(o, Outcome::Ok(data));
                    break;
                }
            }
        }
        assert!(pages.payload.is_empty());
    }
}
