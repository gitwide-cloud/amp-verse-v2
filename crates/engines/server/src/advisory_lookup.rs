//! Match only publisher advisories. Missing and conflicting advisories stay unrated.
use reqwest::{Client, Url, redirect::Policy};
use serde_json::Value;
use std::time::Duration;

fn normalized(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn advisory(
    book: bool,
    google: bool,
    title: &str,
    creator: &str,
    body: &Value,
) -> Result<Option<&'static str>, ()> {
    if google && body["totalItems"] == 0 {
        return Ok(None);
    }
    let rows = body[if google { "items" } else { "results" }]
        .as_array()
        .ok_or(())?;
    let mut found = None;
    for row in rows {
        let (name, by, label) = if google {
            let info = &row["volumeInfo"];
            let Some([author]) = info["authors"].as_array().map(Vec::as_slice) else {
                continue;
            };
            (&info["title"], author, &info["maturityRating"])
        } else if book && row["wrapperType"] == "audiobook" {
            (
                &row["collectionName"],
                &row["artistName"],
                &row["collectionExplicitness"],
            )
        } else if row["kind"] == if book { "ebook" } else { "song" } {
            (
                &row["trackName"],
                &row["artistName"],
                &row["trackExplicitness"],
            )
        } else {
            continue;
        };
        if normalized(name.as_str().unwrap_or_default()) != title
            || normalized(by.as_str().unwrap_or_default()) != creator
        {
            continue;
        }
        let rating = match (book, label.as_str()) {
            (true, Some("MATURE" | "explicit")) => "adult",
            (false, Some("explicit")) => "explicit",
            (false, Some("clean" | "cleaned")) => "all",
            _ => return Ok(None),
        };
        if found.replace(rating).is_some_and(|old| old != rating) {
            return Ok(None);
        }
    }
    Ok(found)
}

pub(super) async fn lookup(
    book: bool,
    title: &str,
    creator: &str,
) -> Result<Option<&'static str>, ()> {
    if [title, creator]
        .iter()
        .any(|v| v.len() > 512 || v.contains(['/', '\\']) || v.chars().any(char::is_control))
    {
        return Ok(None);
    }
    let title = normalized(title);
    let creator = normalized(creator);
    if title.is_empty()
        || creator.is_empty()
        || matches!(
            creator.as_str(),
            "unknown" | "unknown artist" | "unknown author"
        )
    {
        return Ok(None);
    }
    let key = std::env::var("AMP_GOOGLE_BOOKS_API_KEY")
        .ok()
        .filter(|key| book && !key.is_empty());
    let google = key.is_some();
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| ())?;
    let request = if let Some(key) = key {
        let mut url = Url::parse("https://www.googleapis.com/books/v1/volumes").map_err(|_| ())?;
        url.query_pairs_mut()
            .append_pair("q", &format!("intitle:\"{title}\" inauthor:\"{creator}\""))
            .append_pair(
                "fields",
                "totalItems,items(volumeInfo(title,authors,maturityRating))",
            )
            .append_pair("maxResults", "40");
        client.get(url).header("x-goog-api-key", key)
    } else {
        let mut url = Url::parse("https://itunes.apple.com/search").map_err(|_| ())?;
        let mut params = url.query_pairs_mut();
        params
            .append_pair("term", &format!("{title} {creator}"))
            .append_pair("media", if book { "all" } else { "music" })
            .append_pair("limit", "50")
            .append_pair("explicit", "Yes");
        if !book {
            params.append_pair("entity", "song");
        }
        drop(params);
        client.get(url)
    };
    let mut response = request.send().await.map_err(|_| ())?;
    if !response.status().is_success() {
        return Err(());
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
        if data.len() + chunk.len() > 1024 * 1024 {
            return Err(());
        }
        data.extend_from_slice(&chunk);
    }
    advisory(
        book,
        google,
        &title,
        &creator,
        &serde_json::from_slice(&data).map_err(|_| ())?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_music_match_requires_consistent_advisories() {
        let row = |label| json!({"kind":"song","trackName":"Third-Light","artistName":"An Act","trackExplicitness":label});
        let rate = |rows| {
            advisory(
                false,
                false,
                "third light",
                "an act",
                &json!({"results":rows}),
            )
            .unwrap()
        };
        assert_eq!(rate(vec![row("explicit")]), Some("explicit"));
        assert_eq!(rate(vec![row("cleaned")]), Some("all"));
        assert_eq!(rate(vec![row("notExplicit")]), None);
        assert_eq!(rate(vec![row("cleaned"), row("explicit")]), None);
        let mut other = row("cleaned");
        other["artistName"] = json!("Another Act");
        assert_eq!(rate(vec![other]), None);
    }

    #[test]
    fn require_positive_maturity_advisory() {
        let rate = |google, body| advisory(true, google, "the book", "a writer", &body).unwrap();
        let volume = |label| json!({"items":[{"volumeInfo":{"title":"The Book","authors":["A Writer"],"maturityRating":label}}]});
        assert_eq!(rate(true, volume("MATURE")), Some("adult"));
        assert_eq!(rate(true, volume("NOT_MATURE")), None);
        assert_eq!(
            rate(
                false,
                json!({"results":[{"wrapperType":"audiobook","collectionName":"The Book","artistName":"A Writer","collectionExplicitness":"explicit"}]})
            ),
            Some("adult")
        );
    }
}
