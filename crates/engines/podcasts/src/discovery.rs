use crate::{ApiError, Podcasts, bad, failed, feed::http_url, wire::Found};
use serde_json::Value;
use std::time::{Duration, Instant};
const MAX: usize = 1_000_000;
const DAY: Duration = Duration::from_secs(86400);

fn country() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find_map(|locale| {
            locale
                .split(['_', '-'])
                .nth(1)?
                .split('.')
                .next()
                .filter(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_alphabetic()))
                .map(str::to_ascii_lowercase)
        })
        .unwrap_or_else(|| "us".into())
}
fn found(item: &Value) -> Option<Found> {
    let title = item["collectionName"].as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let feed_url = http_url(item["feedUrl"].as_str()?).ok()?.to_string();
    let artwork = item["artworkUrl600"]
        .as_str()
        .and_then(|s| http_url(s).ok())
        .map(String::from)
        .unwrap_or_default();
    Some(Found {
        title: title.chars().take(512).collect(),
        author: item["artistName"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(512)
            .collect(),
        artwork,
        url: feed_url.clone(),
        feed_url,
    })
}
impl Podcasts {
    async fn directory(&self, url: &str) -> Result<Value, ApiError> {
        #[cfg(test)]
        let body = self.fixtures.get(url).ok_or_else(failed)?.clone();
        #[cfg(not(test))]
        let body = crate::transfer::fetch_limit(url, MAX).await?;
        if body.len() > MAX {
            return Err(failed());
        }
        serde_json::from_str(&body).map_err(|_| failed())
    }
    pub(crate) async fn search(&self, query: &str) -> Result<Vec<Found>, ApiError> {
        let query = query.trim();
        if query.is_empty() || query.len() > 512 {
            return Err(bad());
        }
        let mut url = url::Url::parse(
            "https://itunes.apple.com/search?media=podcast&entity=podcast&limit=25",
        )
        .map_err(|_| failed())?;
        url.query_pairs_mut().append_pair("term", query);
        let data = self.directory(url.as_str()).await?;
        Ok(data["results"]
            .as_array()
            .ok_or_else(failed)?
            .iter()
            .filter_map(found)
            .take(25)
            .collect())
    }
    pub(crate) async fn suggested(&mut self) -> Result<Vec<Found>, ApiError> {
        if let Some((at, shows)) = &self.suggestions
            && at.elapsed() < DAY
        {
            return Ok(shows.clone());
        }
        let charts = |cc: &str| {
            format!("https://rss.applemarketingtools.com/api/v2/{cc}/podcasts/top/25/podcasts.json")
        };
        let cc = country();
        let data = match self.directory(&charts(&cc)).await {
            Err(_) if cc != "us" => self.directory(&charts("us")).await?,
            result => result?,
        };
        let ids: Vec<_> = data["feed"]["results"]
            .as_array()
            .ok_or_else(failed)?
            .iter()
            .filter_map(|row| row["id"].as_str()?.parse::<u64>().ok())
            .take(25)
            .collect();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let url = format!(
            "https://itunes.apple.com/lookup?id={}",
            ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
        );
        let lookup = self.directory(&url).await?;
        let rows = lookup["results"].as_array().ok_or_else(failed)?;
        let shows: Vec<_> = ids
            .iter()
            .filter_map(|id| {
                rows.iter()
                    .find(|row| row["collectionId"].as_u64() == Some(*id))
                    .and_then(found)
            })
            .collect();
        self.suggestions = Some((Instant::now(), shows.clone()));
        Ok(shows)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn discovery_is_bounded_and_caches_only_suggestions() {
        let mut p = Podcasts::default();
        let search =
            "https://itunes.apple.com/search?media=podcast&entity=podcast&limit=25&term=A+%26+B";
        let row = json!({"collectionId":1,"collectionName":"First","artistName":"Host","feedUrl":"https://example.org/feed","artworkUrl600":"file:///private"});
        let body =
            json!({"results":[{"collectionName":"Bad","feedUrl":"file:///local"},row]}).to_string();
        p.fixtures.insert(search.into(), body.clone());
        let shows = p.search("A & B").await.unwrap();
        assert_eq!(shows.len(), 1);
        assert_eq!(shows[0].title, "First");
        assert_eq!(shows[0].artwork, "");
        p.fixtures
            .insert(search.into(), json!({"results":vec![row;30]}).to_string());
        assert_eq!(p.search("A & B").await.unwrap().len(), 25);
        p.fixtures.insert(search.into(), " ".repeat(MAX + 1));
        assert!(p.search("A & B").await.is_err());
        p.fixtures.insert(
            "https://rss.applemarketingtools.com/api/v2/us/podcasts/top/25/podcasts.json".into(),
            json!({"feed":{"results":[{"id":"1"}]}}).to_string(),
        );
        p.fixtures
            .insert("https://itunes.apple.com/lookup?id=1".into(), body);
        assert_eq!(p.suggested().await.unwrap().len(), 1);
        p.fixtures.clear();
        assert_eq!(p.suggested().await.unwrap()[0].author, "Host");
        p.suggestions.as_mut().unwrap().0 -= DAY;
        assert!(p.suggested().await.is_err());
    }
}
