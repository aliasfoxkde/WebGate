//! RSS/Atom feed connector.
//!
//! Fetch-only: RSS/Atom feeds have no generic search endpoint, so `search`
//! reports an unsupported capability. Feed content is untrusted evidence.

use std::sync::Arc;

use async_trait::async_trait;
use quick_xml::Reader;
use quick_xml::events::Event;
use url::Url;
use webgate_core::WebGateError;

use crate::http::{Headers, HttpClient};
use crate::{ConnectorDescriptor, EvidenceRecord, SearchRequest, SourceConnector};

/// Configuration for the RSS connector.
#[derive(Clone, Debug)]
pub struct RssConfig {
    pub enabled: bool,
    pub user_agent: String,
}

impl Default for RssConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            user_agent: "WebGate".to_string(),
        }
    }
}

pub struct RssConnector {
    config: RssConfig,
    http: Arc<dyn HttpClient>,
}

impl RssConnector {
    pub fn new(config: RssConfig, http: Arc<dyn HttpClient>) -> Self {
        Self { config, http }
    }
}

/// A single parsed feed item.
#[derive(Default, Clone, Debug)]
struct FeedItem {
    title: Option<String>,
    link: Option<String>,
    description: Option<String>,
    author: Option<String>,
    published: Option<String>,
}

#[async_trait]
impl SourceConnector for RssConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "rss".to_string(),
            display_name: "RSS/Atom".to_string(),
            enabled: self.config.enabled,
            supports_search: false,
            supports_fetch: true,
            supports_crawl: false,
        }
    }

    async fn search(&self, _request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError> {
        Err(WebGateError::UnsupportedCapability(
            "RSS/Atom feeds do not support search; fetch a feed URL instead".to_string(),
        ))
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        let headers: Headers = vec![("User-Agent".to_string(), self.config.user_agent.clone())];
        let response = self.http.get(url.as_str(), &headers).await?;
        if !response.is_success() {
            return Err(WebGateError::Upstream(format!(
                "RSS feed {} returned status {}",
                url, response.status
            )));
        }
        let items = parse_feed(&response.body)?;
        let first = items
            .into_iter()
            .next()
            .ok_or_else(|| WebGateError::Upstream(format!("RSS feed {url} contained no items")))?;
        record_from_item(&url, first)
    }
}

fn record_from_item(feed_url: &Url, item: FeedItem) -> Result<EvidenceRecord, WebGateError> {
    let link = item
        .link
        .clone()
        .unwrap_or_else(|| feed_url.as_str().to_string());
    let canonical = Url::parse(&link)
        .map_err(|e| WebGateError::InvalidRequest(format!("invalid feed item link {link}: {e}")))?;
    Ok(EvidenceRecord {
        evidence_id: format!("rss:item:{}", canonical),
        connector_id: "rss".to_string(),
        source_id: Some(feed_url.as_str().to_string()),
        canonical_url: canonical,
        title: item.title,
        author: item.author,
        published_at: item.published,
        retrieved_at: now_unix_secs(),
        content_type: Some("application/rss+xml".to_string()),
        markdown: item.description,
        content_hash: None,
        metadata: serde_json::json!({ "feed": feed_url.as_str() }),
    })
}

/// Parse RSS 2.0 `<item>` and Atom `<entry>` elements into [`FeedItem`]s.
fn parse_feed(xml: &str) -> Result<Vec<FeedItem>, WebGateError> {
    let mut reader = Reader::from_str(xml);
    let mut items: Vec<FeedItem> = Vec::new();
    let mut current: Option<FeedItem> = None;
    // Depth of the current <item>/<entry> element; 0 means outside an item.
    let mut item_depth = 0usize;
    // Name of the element whose text we are currently capturing.
    let mut text_element: Option<String> = None;
    // Whether we are inside an Atom <author> (name is nested).
    let mut in_atom_author = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name().as_ref().to_vec();
                match name.as_slice() {
                    b"item" | b"entry" => {
                        current = Some(FeedItem::default());
                        item_depth = 1;
                    }
                    b"author" if item_depth > 0 => in_atom_author = true,
                    other if item_depth > 0 => {
                        text_element = Some(String::from_utf8_lossy(other).into_owned());
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                // Atom uses self-closing <link href="..."/>.
                let name = e.local_name().as_ref().to_vec();
                if name.as_slice() == b"link" && item_depth > 0 {
                    if let Some(href) = attribute(&e, b"href") {
                        if let Some(item) = current.as_mut() {
                            item.link = Some(href);
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if item_depth > 0 {
                    if let (Some(item), Some(element)) = (current.as_mut(), text_element.clone()) {
                        let text = e
                            .unescape()
                            .map_err(|err| {
                                WebGateError::Upstream(format!(
                                    "RSS feed contains invalid text: {err}"
                                ))
                            })?
                            .into_owned();
                        assign_field(item, &element, &text, in_atom_author);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = e.local_name().as_ref().to_vec();
                match name.as_slice() {
                    b"item" | b"entry" if item_depth == 1 => {
                        if let Some(item) = current.take() {
                            items.push(item);
                        }
                        item_depth = 0;
                        text_element = None;
                    }
                    b"author" => in_atom_author = false,
                    _ => text_element = None,
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(WebGateError::Upstream(format!(
                    "RSS feed is not well-formed XML: {e}"
                )));
            }
            _ => {}
        }
    }
    Ok(items)
}

fn assign_field(item: &mut FeedItem, element: &str, text: &str, in_atom_author: bool) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    match element {
        "title" => {
            item.title.get_or_insert_with(|| text.to_string());
        }
        "link" => {
            item.link.get_or_insert_with(|| text.to_string());
        }
        "description" | "summary" | "content" => {
            item.description.get_or_insert_with(|| text.to_string());
        }
        "pubDate" | "updated" | "published" | "date" => {
            item.published.get_or_insert_with(|| text.to_string());
        }
        "name" if in_atom_author => {
            item.author.get_or_insert_with(|| text.to_string());
        }
        "author" if !in_atom_author => {
            item.author.get_or_insert_with(|| text.to_string());
        }
        _ => {}
    }
}

fn attribute(event: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    event
        .attributes()
        .flatten()
        .find(|attr| attr.key.local_name().as_ref() == name)
        .and_then(|attr| attr.unescape_value().ok())
        .map(|value| value.into_owned())
}

fn now_unix_secs() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| format!("{}", d.as_secs()))
        .unwrap_or_else(|_| "0".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpResponse;

    struct FakeHttp {
        response: HttpResponse,
    }

    #[async_trait]
    impl HttpClient for FakeHttp {
        async fn get(&self, _url: &str, _headers: &Headers) -> Result<HttpResponse, WebGateError> {
            Ok(self.response.clone())
        }
        async fn post_json(
            &self,
            _url: &str,
            _headers: &Headers,
            _body: &str,
        ) -> Result<HttpResponse, WebGateError> {
            unimplemented!()
        }
    }

    fn connector(body: &str) -> RssConnector {
        RssConnector::new(
            RssConfig {
                enabled: true,
                user_agent: "WebGate-test".to_string(),
            },
            Arc::new(FakeHttp {
                response: HttpResponse::ok(body.to_string()),
            }),
        )
    }

    fn feed_url() -> Url {
        Url::parse("https://example.com/feed.xml").unwrap()
    }

    #[tokio::test]
    async fn parses_rss_items() {
        let xml = r#"<?xml version="1.0"?>
<rss version="2.0"><channel>
  <title>Example</title>
  <item>
    <title>First post</title>
    <link>https://example.com/first</link>
    <description>Hello world</description>
    <pubDate>Mon, 01 Jan 2024 00:00:00 GMT</pubDate>
  </item>
  <item>
    <title>Second post</title>
    <link>https://example.com/second</link>
  </item>
</channel></rss>"#;
        let items = parse_feed(xml).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title.as_deref(), Some("First post"));
        assert_eq!(items[0].link.as_deref(), Some("https://example.com/first"));
        assert_eq!(
            items[0].published.as_deref(),
            Some("Mon, 01 Jan 2024 00:00:00 GMT")
        );
        assert_eq!(items[1].title.as_deref(), Some("Second post"));
    }

    #[tokio::test]
    async fn parses_atom_entries() {
        let xml = r#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <title>Atom post</title>
    <link href="https://example.com/atom"/>
    <summary>Atom summary</summary>
    <updated>2024-01-01T00:00:00Z</updated>
    <author><name>Ada</name></author>
  </entry>
</feed>"#;
        let items = parse_feed(xml).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title.as_deref(), Some("Atom post"));
        assert_eq!(items[0].link.as_deref(), Some("https://example.com/atom"));
        assert_eq!(items[0].author.as_deref(), Some("Ada"));
    }

    #[tokio::test]
    async fn fetch_returns_first_item_record() {
        let xml = r#"<rss><channel><item><title>Only</title><link>https://example.com/only</link></item></channel></rss>"#;
        let record = connector(xml).fetch(feed_url()).await.unwrap();
        assert_eq!(record.title.as_deref(), Some("Only"));
        assert_eq!(record.canonical_url.as_str(), "https://example.com/only");
        assert_eq!(record.connector_id, "rss");
    }

    #[tokio::test]
    async fn search_is_unsupported() {
        let err = connector("<rss/>")
            .search(SearchRequest {
                query: "x".to_string(),
                limit: None,
                cursor: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, WebGateError::UnsupportedCapability(_)));
    }

    #[tokio::test]
    async fn malformed_xml_is_reported() {
        let err = connector("<rss><channel></rss>")
            .fetch(feed_url())
            .await
            .unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
    }
}
