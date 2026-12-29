use std::{io::Read, sync::LazyLock, time::Duration};

use anyhow::{Context, Result, ensure};
use quick_xml::{Reader, events::Event};
use scraper::{ElementRef, Html, Node, Selector};
use serde_json::{Value, json};
use ureq::{Agent, Body, http::Response};
use url::Url;

use crate::extract::{Extracted, Passage, decode, passages, pdf_text, push_reference};

const TIMEOUT: Duration = Duration::from_secs(20);
const LARGEST_PAGE: u64 = 10 * 1024 * 1024;
const LONGEST_README: usize = 15_000;
const TRANSCRIPT_CHUNK: usize = 1400;
const ENOUGH_TEXT: usize = 500;
const SKIPPED: [&str; 13] = [
    "script", "style", "noscript", "iframe", "svg", "nav", "footer", "header", "aside", "form",
    "template", "button", "select",
];
const BLOCKS: [&str; 22] = [
    "p",
    "div",
    "section",
    "article",
    "main",
    "ul",
    "ol",
    "table",
    "tr",
    "pre",
    "blockquote",
    "figure",
    "figcaption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "dl",
    "dt",
    "dd",
];
const GITHUB_PAGES: [&str; 12] = [
    "trending",
    "features",
    "about",
    "marketplace",
    "login",
    "join",
    "search",
    "explore",
    "settings",
    "topics",
    "sponsors",
    "orgs",
];

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .build()
        .into()
});

pub fn fetch(location: &str) -> Result<Extracted> {
    let url = Url::parse(location)?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "only web pages can be saved"
    );
    if let Some(video) = youtube_id(&url) {
        return youtube(&video);
    }
    if let Some(query) = google_query(&url) {
        return Ok(Extracted {
            title: format!("{query} - Google Search"),
            site: "Google".into(),
            passages: vec![Passage::text(format!(
                "User searched Google for \"{query}\""
            ))],
            ..Extracted::default()
        });
    }
    let special = if let Some(repository) = github_repository(&url) {
        github(&repository)
    } else if is_post(&url) {
        x_post(&url)
    } else {
        return page(&url);
    };
    special.or_else(|_| page(&url))
}

pub fn needs_fetch(location: &str) -> bool {
    Url::parse(location).is_ok_and(|url| youtube_id(&url).is_some())
}

fn host(url: &Url) -> &str {
    let host = url.host_str().unwrap_or_default();
    host.strip_prefix("www.")
        .or(host.strip_prefix("m."))
        .unwrap_or(host)
}

fn youtube_id(url: &Url) -> Option<String> {
    let mut path = url.path_segments()?;
    let id = match host(url) {
        "youtu.be" => path.next()?.to_owned(),
        "youtube.com" => match path.next()? {
            "watch" => url
                .query_pairs()
                .find(|(name, _)| name == "v")?
                .1
                .into_owned(),
            "shorts" | "embed" | "live" | "v" => path.next()?.to_owned(),
            _ => return None,
        },
        _ => return None,
    };
    let valid = id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
    valid.then_some(id)
}

fn google_query(url: &Url) -> Option<String> {
    let google = host(url).starts_with("google.") && url.path() == "/search";
    let query = google
        .then(|| url.query_pairs().find(|(name, _)| name == "q"))??
        .1;
    let query = query.trim();
    (!query.is_empty()).then(|| query.to_owned())
}

fn github_repository(url: &Url) -> Option<String> {
    let parts: Vec<&str> = url
        .path_segments()?
        .filter(|part| !part.is_empty())
        .collect();
    match parts.as_slice() {
        [owner, name] if host(url) == "github.com" && !GITHUB_PAGES.contains(owner) => {
            Some(format!("{owner}/{name}"))
        }
        _ => None,
    }
}

fn is_post(url: &Url) -> bool {
    matches!(host(url), "x.com" | "twitter.com") && url.path().contains("/status/")
}

fn read_json(mut response: Response<Body>) -> Result<Value> {
    Ok(serde_json::from_slice(&read(&mut response)?)?)
}

fn read(response: &mut Response<Body>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(LARGEST_PAGE)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn field(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().trim().to_owned()
}

fn github(repository: &str) -> Result<Extracted> {
    let api = format!("https://api.github.com/repos/{repository}");
    let about = read_json(AGENT.get(&api).call()?)?;
    let readme = AGENT
        .get(format!("{api}/readme"))
        .header("Accept", "application/vnd.github.raw+json")
        .call()
        .map_err(anyhow::Error::from)
        .and_then(|mut response| decode(&read(&mut response)?))
        .unwrap_or_default();
    let description = field(&about, "description");
    let topics: Vec<&str> = about["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut text = format!("Repository: {repository}\n\n{description}\n\n");
    if !topics.is_empty() {
        text.push_str(&format!("Topics: {}\n\n", topics.join(", ")));
    }
    text.push_str(&readme[..readme.floor_char_boundary(LONGEST_README)]);
    Ok(Extracted {
        title: repository.to_owned(),
        site: "GitHub".into(),
        author: field(&about["owner"], "login"),
        description,
        passages: passages(&text),
        ..Extracted::default()
    })
}

fn x_post(url: &Url) -> Result<Extracted> {
    let response = AGENT
        .get("https://publish.x.com/oembed")
        .query("url", url.as_str())
        .query("omit_script", "1")
        .call()?;
    let post = read_json(response)?;
    let author = field(&post, "author_name");
    let text = readable(&field(&post, "html")).text;
    ensure!(!text.is_empty(), "this post has no text");
    Ok(Extracted {
        title: format!("{author} on X"),
        site: "X".into(),
        author,
        passages: passages(&text),
        ..Extracted::default()
    })
}

fn youtube(video: &str) -> Result<Extracted> {
    let request = json!({
        "videoId": video,
        "context": {"client": {"clientName": "ANDROID", "clientVersion": "20.10.38"}},
    });
    let player = read_json(
        AGENT
            .post("https://www.youtube.com/youtubei/v1/player")
            .send_json(request)?,
    )?;
    let details = &player["videoDetails"];
    let title = field(details, "title");
    ensure!(!title.is_empty(), "this video is not available");
    let description = field(details, "shortDescription");
    let mut all = passages(&description);
    let tracks = player["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"].as_array();
    if let Some(address) = tracks.and_then(|tracks| caption_address(tracks))
        && let Ok(mut response) = AGENT.get(address).call()
    {
        all.extend(transcript(&decode(&read(&mut response)?)?)?);
    }
    if all.is_empty() {
        all.push(Passage::text(title.clone()));
    }
    Ok(Extracted {
        title,
        site: "YouTube".into(),
        author: field(details, "author"),
        description: description.lines().next().unwrap_or_default().to_owned(),
        passages: all,
        ..Extracted::default()
    })
}

fn caption_address(tracks: &[Value]) -> Option<&str> {
    let rank = |track: &&Value| {
        let english = track["languageCode"]
            .as_str()
            .is_some_and(|code| code.starts_with("en"));
        let automatic = track["kind"] == "asr";
        (!english, automatic)
    };
    tracks.iter().min_by_key(rank)?["baseUrl"].as_str()
}

fn transcript(xml: &str) -> Result<Vec<Passage>> {
    let mut reader = Reader::from_str(xml);
    let mut chunks = Vec::new();
    let mut text = String::new();
    let mut start = 0.0;
    loop {
        match reader.read_event()? {
            Event::Start(tag) if matches!(tag.local_name().as_ref(), "p" | "text") => {
                if text.len() > TRANSCRIPT_CHUNK {
                    chunks.push(Passage::at(start, std::mem::take(&mut text)));
                }
                if text.is_empty() {
                    start = caption_seconds(&tag);
                } else {
                    text.push(' ');
                }
            }
            Event::Text(part) => text.push_str(part.trim_matches('\n')),
            Event::GeneralRef(name) => push_reference(&name, &mut text),
            Event::Eof => break,
            _ => {}
        }
    }
    if !text.trim().is_empty() {
        chunks.push(Passage::at(start, text));
    }
    Ok(chunks)
}

fn caption_seconds(tag: &quick_xml::events::BytesStart) -> f64 {
    let number = |name: &str| {
        let attribute = tag
            .attributes()
            .flatten()
            .find(|attribute| attribute.key.as_ref() == name)?;
        attribute.value.parse::<f64>().ok()
    };
    number("start")
        .or_else(|| number("t").map(|milliseconds| milliseconds / 1000.0))
        .unwrap_or_default()
}

fn page(url: &Url) -> Result<Extracted> {
    let result = AGENT
        .get(url.as_str())
        .header("Accept-Language", "en,*;q=0.5")
        .call();
    let mut response = match result {
        Ok(response) => response,
        Err(error) => {
            return reddit_title(url).with_context(|| format!("could not open this page: {error}"));
        }
    };
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|kind| kind.to_str().ok())
        .unwrap_or("text/html")
        .to_lowercase();
    let bytes = read(&mut response)?;
    if kind.starts_with("application/pdf") {
        let name = url
            .path_segments()
            .and_then(|mut parts| parts.next_back())
            .unwrap_or_default();
        return Ok(Extracted {
            title: name.to_owned(),
            site: host(url).to_owned(),
            passages: passages(&pdf_text(&bytes)?),
            ..Extracted::default()
        });
    }
    ensure!(
        kind.starts_with("text/")
            || kind.contains("html")
            || kind.contains("json")
            || kind.contains("xml"),
        "this address is not a readable page"
    );
    let source = decode(&bytes)?;
    if !kind.contains("html") {
        return Ok(Extracted {
            title: url.path().to_owned(),
            site: host(url).to_owned(),
            passages: passages(&source),
            ..Extracted::default()
        });
    }
    let page = readable(&source);
    ensure!(
        !page.text.is_empty() || !page.title.is_empty(),
        "this page has no text"
    );
    let text = if page.text.is_empty() {
        &page.description
    } else {
        &page.text
    };
    Ok(Extracted {
        site: if page.site.is_empty() {
            host(url).to_owned()
        } else {
            page.site
        },
        passages: passages(text),
        title: page.title,
        author: page.author,
        description: page.description,
        ..Extracted::default()
    })
}

fn reddit_title(url: &Url) -> Option<Extracted> {
    let mut parts = url.path_segments()?;
    if !host(url).ends_with("reddit.com") || parts.next()? != "r" {
        return None;
    }
    let community = parts.next()?;
    let slug = parts
        .nth(2)
        .filter(|slug| !slug.is_empty())?
        .replace('_', " ");
    Some(Extracted {
        title: slug.clone(),
        site: "Reddit".into(),
        passages: vec![Passage::text(format!("{slug}\n\nPosted in r/{community}"))],
        ..Extracted::default()
    })
}

pub struct Readable {
    pub title: String,
    pub site: String,
    pub author: String,
    pub description: String,
    pub text: String,
}

pub fn readable(source: &str) -> Readable {
    let page = Html::parse_document(source);
    let select = |css: &str| {
        let selector = Selector::parse(css).ok()?;
        page.select(&selector).next()
    };
    let meta = |names: &[&str]| {
        names
            .iter()
            .filter_map(|name| {
                select(&format!("meta[property='{name}'], meta[name='{name}']"))?.attr("content")
            })
            .map(|value| value.trim().to_owned())
            .find(|value| !value.is_empty())
            .unwrap_or_default()
    };
    let title = select("title").map(|title| tidy(&title.text().collect::<String>()));
    let text = ["article", "main, [role=main]"]
        .iter()
        .filter_map(|css| select(css).map(text_of))
        .find(|text| text.len() > ENOUGH_TEXT)
        .unwrap_or_else(|| text_of(select("body").unwrap_or(page.root_element())));
    Readable {
        title: title
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| meta(&["og:title"])),
        site: meta(&["og:site_name"]),
        author: meta(&["author", "article:author"]),
        description: meta(&["description", "og:description"]),
        text,
    }
}

fn text_of(root: ElementRef) -> String {
    let mut text = String::new();
    let mut waiting = vec![(*root, false)];
    while let Some((node, leaving)) = waiting.pop() {
        match node.value() {
            Node::Text(part) => {
                let words = tidy(part);
                if part.starts_with(char::is_whitespace) && !text.ends_with(char::is_whitespace) {
                    text.push(' ');
                }
                text.push_str(&words);
                if !words.is_empty() && part.ends_with(char::is_whitespace) {
                    text.push(' ');
                }
            }
            Node::Element(element) => {
                let name = element.name();
                if SKIPPED.contains(&name) {
                    continue;
                }
                if BLOCKS.contains(&name) {
                    text.push_str("\n\n");
                } else if matches!(name, "br" | "li") && !leaving {
                    text.push('\n');
                }
                if leaving {
                    continue;
                }
                match name {
                    "h1" | "h2" | "h3" | "h4" => text.push_str("# "),
                    "li" => text.push_str("- "),
                    "td" | "th" => text.push(' '),
                    _ => {}
                }
                waiting.push((node, true));
                waiting.extend(node.children().rev().map(|child| (child, false)));
            }
            _ => {}
        }
    }
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim) {
        let empty = matches!(line, "" | "-" | "#");
        if !empty {
            lines.push(line);
        } else if lines.last().is_some_and(|last| !last.is_empty()) {
            lines.push("");
        }
    }
    lines.join("\n").trim().to_owned()
}

fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(url: &str) -> Url {
        Url::parse(url).unwrap()
    }

    #[test]
    fn special_sites_are_recognised() {
        let video = Some("aircAruvnKk".to_owned());
        assert_eq!(
            youtube_id(&parse("https://www.youtube.com/watch?t=9&v=aircAruvnKk")),
            video
        );
        assert_eq!(
            youtube_id(&parse("https://youtu.be/aircAruvnKk?si=x")),
            video
        );
        assert_eq!(
            youtube_id(&parse("https://m.youtube.com/shorts/aircAruvnKk")),
            video
        );
        assert_eq!(youtube_id(&parse("https://www.youtube.com/@channel")), None);
        assert_eq!(
            github_repository(&parse("https://github.com/rust-lang/rust")).unwrap(),
            "rust-lang/rust"
        );
        assert_eq!(
            github_repository(&parse("https://github.com/rust-lang/rust/issues")),
            None
        );
        assert_eq!(
            github_repository(&parse("https://github.com/topics/rust")),
            None
        );
        assert_eq!(
            google_query(&parse("https://www.google.com/search?q=red+shoes")).unwrap(),
            "red shoes"
        );
        assert!(is_post(&parse("https://x.com/someone/status/1")));
    }

    #[test]
    fn page_text_leaves_menus_out() {
        let page = readable(
            "<html><head><title> A  page </title><meta name=author content=Ann></head><body><nav>Menu</nav>\
             <h1>Bread</h1><p>Mix <b>flour</b> and&nbsp;water.</p><ul><li>One</li><li>Two</li></ul>\
             <script>bad()</script></body></html>",
        );
        assert_eq!(
            (page.title.as_str(), page.author.as_str()),
            ("A page", "Ann")
        );
        assert_eq!(page.text, "# Bread\n\nMix flour and water.\n\n- One\n- Two");
    }

    #[test]
    fn both_caption_formats_keep_their_times() {
        let modern = "<timedtext><body><p t=\"4220\" d=\"1\">It&#39;s</p><p t=\"9000\"><s>one</s><s> two</s></p></body></timedtext>";
        let chunks = transcript(modern).unwrap();
        assert_eq!(
            (chunks[0].seconds, chunks[0].text.as_str()),
            (Some(4.22), "It's one two")
        );
        let classic = format!(
            "<transcript>{}</transcript>",
            "<text start=\"7.5\">word word word</text>".repeat(200)
        );
        let chunks = transcript(&classic).unwrap();
        assert!(chunks.len() == 3 && chunks[1].seconds == Some(7.5));
    }

    #[test]
    fn blocked_reddit_posts_keep_their_title() {
        let url = parse("https://www.reddit.com/r/rust/comments/1abc/why_i_like_rust/");
        assert_eq!(reddit_title(&url).unwrap().title, "why i like rust");
        assert!(reddit_title(&parse("https://example.com/r/a/comments/b/c")).is_none());
    }
}
