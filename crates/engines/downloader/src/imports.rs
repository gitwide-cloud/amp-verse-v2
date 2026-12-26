use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

struct Preview {
    provider: String,
    url: String,
    at: Instant,
    list: Value,
}
#[derive(Default)]
pub(super) struct Imports {
    previews: VecDeque<Preview>,
    jobs: VecDeque<Arc<Mutex<Value>>>,
}
impl Imports {
    pub fn remember(&mut self, provider: &str, url: &str, list: &Value) {
        self.previews.truncate(7);
        self.previews.push_front(Preview {
            provider: provider.into(),
            url: url.into(),
            at: Instant::now(),
            list: list.clone(),
        });
    }
    pub fn recent(&self) -> Value {
        Value::Array(
            self.jobs
                .iter()
                .map(|j| j.lock().unwrap().clone())
                .collect(),
        )
    }
    pub fn begin(
        &mut self,
        ctx: &Ctx,
        provider: &str,
        url: &str,
        read: impl Future<Output = Result<Value, ApiError>> + Send + 'static,
        tasks: &mut tokio::task::JoinSet<()>,
    ) -> Result<Value, ApiError> {
        while tasks.try_join_next().is_some() {}
        if tasks.len() > 4 {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Wait for an import to finish.",
            ));
        }
        self.previews
            .retain(|p| p.at.elapsed() < Duration::from_secs(900));
        let cached = self
            .previews
            .iter()
            .find(|p| p.provider == provider && p.url == url)
            .map(|p| p.list.clone());
        let name = cached
            .as_ref()
            .and_then(|v| v["title"].as_str())
            .unwrap_or(provider);
        let response = json!({"import":uuid::Uuid::new_v4().to_string(),"name":name});
        let job = Arc::new(Mutex::new(response.clone()));
        if self.jobs.len() >= 24
            && let Some(i) = self.jobs.iter().rposition(|v| Arc::strong_count(v) == 1)
        {
            self.jobs.remove(i);
        }
        self.jobs.push_front(job.clone());
        let ctx = ctx.clone();
        let url = url.to_owned();
        let bus = ctx.clone();
        let report = move |step: &str, done: usize, total: usize, extra: Value| {
            let mut j = job.lock().unwrap();
            j["step"] = json!(step);
            j["done"] = json!(done);
            j["total"] = json!(total);
            if let Value::Object(fields) = extra {
                j.as_object_mut().unwrap().extend(fields)
            }
            bus.announce("downloader.import_progress", j.clone());
        };
        report(
            "reading",
            0,
            cached
                .as_ref()
                .and_then(|v| v["tracks"].as_array())
                .map_or(0, Vec::len),
            Value::Null,
        );
        tasks.spawn(async move {
            let mut total = 0;
            let result: Result<Value, ApiError> = async {
                let list = match cached {
                    Some(v) => v,
                    None => read.await?,
                };
                total = list["tracks"].as_array().ok_or_else(bad)?.len();
                report("matching", 0, total, json!({"name":list["title"]}));
                let body = m3u::export(&list, &url)?;
                report("saving", 0, total, Value::Null);
                match ctx
                    .ask("playlists", "import_source", json!({"body":body}))
                    .await
                {
                    Outcome::Ok(v) if v["id"].is_string() => Ok(v["id"].clone()),
                    Outcome::Error(e) => Err(e),
                    _ => Err(failed()),
                }
            }
            .await;
            match result {
                Ok(id) => report("done", total, total, json!({"playlist":id})),
                Err(e) => report(
                    "failed",
                    0,
                    total,
                    json!({"message":e.message,"code":e.code}),
                ),
            }
        });
        Ok(response)
    }
}
