use amp_engine_sdk::*;
use async_trait::async_trait;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::{task::JoinHandle, time::sleep};

#[derive(Default)]
pub struct Demo {
    clock: Option<JoinHandle<()>>,
}
impl Drop for Demo {
    fn drop(&mut self) {
        if let Some(clock) = self.clock.take() {
            clock.abort()
        }
    }
}
#[async_trait]
impl Engine for Demo {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "demo".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: vec![
                MethodSpec::local("echo"),
                MethodSpec::local("fail"),
                MethodSpec {
                    timeout_ms: 1000,
                    ..MethodSpec::local("slow")
                },
                MethodSpec::local("panic"),
            ],
            topics: vec!["demo.clock".into()],
            module: None,
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        self.stop().await;
        self.clock = Some(tokio::spawn(async move {
            loop {
                sleep(Duration::from_secs(1)).await;
                let unix_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                ctx.announce("demo.clock", serde_json::json!({ "unix_ms":unix_ms }));
            }
        }));
        Ok(())
    }
    async fn handle(&mut self, req: Request, _: &Ctx) -> Outcome {
        match req.method.as_str() {
            "echo" => Outcome::Ok(req.params),
            "fail" => Outcome::error(ErrorCode::Failed, "Demo failure."),
            "slow" => {
                sleep(Duration::from_secs(10)).await;
                Outcome::Ok(req.params)
            }
            "panic" => panic!("Demo panic"),
            _ => Outcome::error(ErrorCode::NotImplemented, "Unknown demo method."),
        }
    }
    async fn stop(&mut self) {
        if let Some(clock) = self.clock.take() {
            clock.abort();
            let _ = clock.await;
        }
    }
}
