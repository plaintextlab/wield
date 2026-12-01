//! Problems reported with an NVIDIA driver version, from NVIDIA's own GeForce forums.
//!
//! The forums sit on a JSON API (`api-forums.nvidia.com`, the one the forum pages themselves load):
//! - NVIDIA posts one official "GeForce GRD <version> Feedback Thread" per driver. Its first post lists the
//!   **Open Issues** NVIDIA has confirmed for that version, and its replies are user feedback.
//! - Users post bug reports in the same Game Ready Drivers community, usually naming the version in the title.
//!
//! No HTML is scraped. If the API can't be reached or changes shape, the lookup fails with an error the UI
//! shows as "couldn't check for reported issues".

use serde_json::Value;

const API: &str = "https://api-forums.nvidia.com/forums-api/1.0";
/// NVIDIA's "Game Ready Drivers" community on the GeForce forums.
const COMMUNITY: u32 = 13;
/// The forum's driver feedback section, for when there's no thread to link to.
pub const FORUM_URL: &str = "https://www.nvidia.com/en-us/geforce/forums/game-ready-drivers/13/";

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub title: String,
    pub url: String,
    pub replies: u32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct DriverIssues {
    pub version: String,
    /// NVIDIA's official feedback thread for this version, if it has one.
    pub thread: Option<Thread>,
    /// Issues NVIDIA lists as still open in that thread.
    pub open_issues: Vec<String>,
    /// Users' own reports naming this version, most discussed first.
    pub reports: Vec<Thread>,
}

impl DriverIssues {
    pub fn has_issues(&self) -> bool {
        !self.open_issues.is_empty() || !self.reports.is_empty()
    }

    /// "NVIDIA lists 2 open issues · 5 user reports" (empty when nothing was reported).
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        match self.open_issues.len() {
            0 => {}
            1 => parts.push("NVIDIA lists 1 open issue".to_string()),
            n => parts.push(format!("NVIDIA lists {n} open issues")),
        }
        match self.reports.len() {
            0 => {}
            1 => parts.push("1 user report on NVIDIA's forum".to_string()),
            n => parts.push(format!("{n} user reports on NVIDIA's forum")),
        }
        parts.join(" · ")
    }

    /// Where to read more: the feedback thread, or the forum.
    pub fn source_url(&self) -> &str {
        self.thread.as_ref().map(|t| t.url.as_str()).unwrap_or(FORUM_URL)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Topic {
    pub id: u64,
    pub title: String,
    pub replies: u32,
    /// Posted by NVIDIA staff.
    pub official: bool,
    /// The first post, as Markdown (may be empty in search results).
    pub body: String,
}

/// Looks up what's been reported for an NVIDIA driver version, e.g. "621.40". Takes a few seconds.
pub fn lookup(version: &str) -> Result<DriverIssues, String> {
    let fail = |e: String| format!("Couldn't check for reported issues: {e}");
    // Search is required: without it Wield can't say whether users reported problems.
    let mut topics = fetch(&format!("{API}/search?query={}&_page=1&_pageSize=50&communities={COMMUNITY}", crate::win::shell::url_encode(version))).map_err(fail)?;
    // NVIDIA pins the newest driver's feedback thread; the search index can lag behind it.
    if let Ok(pinned) = fetch(&format!("{API}/communities/pinned?_page=1&_pageSize=10&id={COMMUNITY}&sort=recent&status=default&type=all")) {
        topics.extend(pinned);
    }
    let mut d = classify(version, &topics);
    // Search results can leave out the first post; fetch the thread itself for its Open Issues.
    if let Some(id) = official_thread(version, &topics).filter(|t| t.body.trim().is_empty()).map(|t| t.id) {
        if let Ok(full) = fetch(&format!("{API}/topics?id={id}")) {
            if let Some(t) = full.first() {
                d.open_issues = open_issues(&t.body);
            }
        }
    }
    Ok(d)
}

fn fetch(url: &str) -> Result<Vec<Topic>, String> {
    let (status, body) = crate::win::http::get_url(url)?;
    if status != 200 {
        return Err(format!("NVIDIA's forum answered HTTP {status}."));
    }
    parse_topics(&body)
}

/// Reads topics from any of the forum API's answers: search (`discussion`/`support`), community lists
/// (`topics`) or a single topic (`topic`).
pub fn parse_topics(body: &[u8]) -> Result<Vec<Topic>, String> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "unexpected answer from NVIDIA's forum.".to_string())?;
    if v["success"].as_bool() != Some(true) {
        return Err("NVIDIA's forum didn't answer the request.".into());
    }
    let data = &v["data"];
    let mut raw: Vec<&Value> = Vec::new();
    for key in ["discussion", "support", "topics"] {
        if let Some(a) = data[key].as_array() {
            raw.extend(a);
        }
    }
    if data["topic"].is_object() {
        raw.push(&data["topic"]);
    }
    if raw.is_empty() && !["discussion", "support", "topics", "topic"].iter().any(|k| !data[*k].is_null()) {
        return Err("unexpected answer from NVIDIA's forum.".into());
    }
    Ok(raw
        .into_iter()
        .filter(|t| t["isVisible"].as_i64().unwrap_or(1) == 1)
        .filter_map(|t| {
            let id = t["id"].as_u64().or_else(|| t["id"].as_str().and_then(|s| s.parse().ok()))?;
            Some(Topic {
                id,
                title: clean_title(t["title"].as_str().unwrap_or_default()),
                replies: t["replyCount"].as_u64().unwrap_or(0) as u32,
                official: t["user"]["aclactions"]["officialreply"].as_bool().unwrap_or(false),
                body: t["firstComment"]["body"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect())
}

/// Search results highlight matches with `<span>` tags; drop them and decode the few entities used.
fn clean_title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// True when `text` names `version` on its own: "621.40" matches "Driver 621.40:" but not "621.401" or "1621.40".
pub fn mentions(text: &str, version: &str) -> bool {
    if version.is_empty() {
        return false;
    }
    let b = text.as_bytes();
    text.match_indices(version).any(|(i, _)| {
        let before = i.checked_sub(1).map(|j| b[j]);
        let after = b.get(i + version.len()).copied();
        !before.is_some_and(|c| c.is_ascii_digit() || c == b'.') && !after.is_some_and(|c| c.is_ascii_digit())
    })
}

fn official_thread<'a>(version: &str, topics: &'a [Topic]) -> Option<&'a Topic> {
    topics.iter().find(|t| t.official && t.title.to_lowercase().contains("feedback thread") && mentions(&t.title, version))
}

/// Sorts topics into NVIDIA's feedback thread and users' reports for `version`.
pub fn classify(version: &str, topics: &[Topic]) -> DriverIssues {
    let thread = official_thread(version, topics);
    let mut reports: Vec<Thread> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for t in topics {
        if t.official || !mentions(&t.title, version) || !seen.insert(t.id) {
            continue;
        }
        reports.push(Thread { title: t.title.clone(), url: topic_url(t.id, &t.title), replies: t.replies });
    }
    reports.sort_by(|a, b| b.replies.cmp(&a.replies));
    DriverIssues {
        version: version.to_string(),
        thread: thread.map(|t| Thread { title: t.title.clone(), url: topic_url(t.id, &t.title), replies: t.replies }),
        open_issues: thread.map(|t| open_issues(&t.body)).unwrap_or_default(),
        reports,
    }
}

/// The forum page for a topic, e.g. ".../13/592767/geforce-grd-62124-feedback-thread-released-111226/".
pub fn topic_url(id: u64, title: &str) -> String {
    let mut slug = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if c.is_whitespace() || c == '-' {
            if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        }
    }
    let slug = slug.trim_end_matches('-');
    format!("{FORUM_URL}{id}/{slug}/")
}

/// The bullet list under "Open Issues" in NVIDIA's feedback-thread post (Markdown). "N/A" means none.
pub fn open_issues(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    for line in body.lines() {
        let t = line.trim();
        let heading = t.trim_matches(|c: char| c == '*' || c == '#' || c == ':' || c == '_' || c.is_whitespace()).to_lowercase();
        if !inside {
            inside = heading == "open issues" || heading == "known issues" || heading.starts_with("open issues in");
            continue;
        }
        if let Some(item) = t.strip_prefix("* ").or_else(|| t.strip_prefix("- ")).or_else(|| t.strip_prefix("• ")) {
            out.push(item.trim().to_string());
        } else if t.is_empty() {
            if !out.is_empty() {
                break;
            }
        } else if t.starts_with("**") || t.starts_with('#') {
            break;
        } else if let Some(last) = out.last_mut() {
            // A bullet that wrapped onto the next line.
            last.push(' ');
            last.push_str(t);
        } else {
            // A lone line such as "N/A".
            out.push(t.to_string());
        }
    }
    out.retain(|i| {
        let l = i.trim_end_matches('.').to_lowercase();
        !l.is_empty() && l != "n/a" && l != "none"
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREAD_BODY: &str = "Our new GeForce Game Ready Driver optimizes your system.\n\n**Fixed Gaming Bugs:**\n* Judgement may fail to launch after updating\nto driver 616.56 [6681537]\n\n**Fixed General Bugs:**\nN/A\n\n**Open Issues**\n* “Prefer Maximum Performance” Power Management Mode may not be applied correctly [6007998]\n* Assassin's Creed Shadows may crash to desktop after extended gameplay after updating\nto driver 616.56 [6685219]\n\n**Game Ready Driver v617.14 Release Notes** - [Click Here](https://us.download.nvidia.com/x.pdf)\n";

    #[test]
    fn reads_open_issues() {
        let v = open_issues(THREAD_BODY);
        assert_eq!(v.len(), 2);
        assert!(v[0].starts_with("“Prefer Maximum Performance”"));
        assert_eq!(v[1], "Assassin's Creed Shadows may crash to desktop after extended gameplay after updating to driver 616.56 [6685219]");
        // None listed.
        assert!(open_issues("**Fixed General Bugs:**\n* x\n\n**Open Issues:**\n* N/A\n\n**Release Notes**").is_empty());
        assert!(open_issues("**Open Issues**\nN/A\n").is_empty());
        assert!(open_issues("**Fixed Gaming Bugs:**\n* N/A\n").is_empty());
        assert_eq!(open_issues("Open Issues:\n- Flicker on some monitors.\n"), vec!["Flicker on some monitors."]);
    }

    #[test]
    fn matches_versions_exactly() {
        assert!(mentions("RTX 5070 / 616.92: Netflix black screen", "616.92"));
        assert!(mentions("Driver 621.40.", "621.40"));
        assert!(mentions("GeForce GRD 621.40 Feedback Thread", "621.40"));
        assert!(!mentions("Driver 621.401", "621.40"));
        assert!(!mentions("Driver 1621.40", "621.40"));
        assert!(!mentions("Driver 5621.40", "621.40"));
        assert!(!mentions("anything", ""));
    }

    #[test]
    fn builds_forum_links() {
        assert_eq!(
            topic_url(592767, "GeForce GRD 621.24 Feedback Thread (Released 11/12/26)"),
            "https://www.nvidia.com/en-us/geforce/forums/game-ready-drivers/13/592767/geforce-grd-62124-feedback-thread-released-111226/"
        );
        assert_eq!(clean_title("Black screen with <span class=\"highlight\">616.92</span> &amp; HDR"), "Black screen with 616.92 & HDR");
    }

    #[test]
    fn reads_forum_answers() {
        let search = br#"{"success":true,"errors":[],"data":{
            "discussion":[
              {"id":590373,"title":"GeForce GRD <span class=\"highlight\">616.92</span> Feedback Thread (Released 9/9/26)","isVisible":1,"replyCount":281,"user":{"aclactions":{"officialreply":true}},"firstComment":{"body":"**Open Issues**\n* Flicker [1]\n"}},
              {"id":590811,"title":"After updating to version <span class=\"highlight\">616.92</span>","isVisible":1,"replyCount":2,"user":{"aclactions":{"officialreply":false}}},
              {"id":590999,"title":"Hidden <span class=\"highlight\">616.92</span>","isVisible":0,"replyCount":9,"user":{"aclactions":{"officialreply":false}}}],
            "discussionTotal":3,
            "support":[
              {"id":590743,"title":"RTX 5080 Random Black Screen","isVisible":1,"replyCount":20,"user":{"aclactions":{"officialreply":false}}},
              {"id":591609,"title":"RTX 5070 / <span class=\"highlight\">616.92</span>: Netflix black screen","isVisible":1,"replyCount":6,"user":{"aclactions":{"officialreply":false}}}],
            "supportTotal":2}}"#;
        let topics = parse_topics(search).unwrap();
        assert_eq!(topics.len(), 4);
        let d = classify("616.92", &topics);
        let t = d.thread.as_ref().unwrap();
        assert_eq!(t.replies, 281);
        assert!(t.url.ends_with("/13/590373/geforce-grd-61692-feedback-thread-released-9926/"));
        assert_eq!(d.open_issues, vec!["Flicker [1]"]);
        // Only titles naming the version count, most discussed first; the body-only match is left out.
        assert_eq!(d.reports.iter().map(|r| r.replies).collect::<Vec<_>>(), vec![6, 2]);
        assert!(d.has_issues());
        assert_eq!(d.summary(), "NVIDIA lists 1 open issue · 2 user reports on NVIDIA's forum");
        assert_eq!(d.source_url(), t.url);

        let none = classify("999.99", &topics);
        assert!(!none.has_issues());
        assert_eq!(none.summary(), "");
        assert_eq!(none.source_url(), FORUM_URL);
    }

    #[test]
    fn reads_single_topic_and_rejects_junk() {
        let one = br#"{"success":true,"data":{"topic":{"id":"593258","title":"GeForce GRD 621.40 Feedback Thread (Released 11/24/26)","replyCount":170,"user":{"aclactions":{"officialreply":true}},"firstComment":{"body":"**Open Issues**\nN/A"}}}}"#;
        let t = parse_topics(one).unwrap();
        assert_eq!(t[0].id, 593258);
        assert!(t[0].official);
        let d = classify("621.40", &t);
        assert!(d.thread.is_some() && d.open_issues.is_empty() && !d.has_issues());
        assert!(parse_topics(b"<html>maintenance</html>").is_err());
        assert!(parse_topics(br#"{"success":false,"errors":["x"]}"#).is_err());
        assert!(parse_topics(br#"{"success":true,"data":{"something":1}}"#).is_err());
        // An empty search is a valid answer.
        assert!(parse_topics(br#"{"success":true,"data":{"discussion":[],"support":[]}}"#).unwrap().is_empty());
    }

    /// Asks NVIDIA's forum; run with --ignored.
    #[test]
    #[ignore]
    fn live_lookup() {
        let d = lookup("616.92").unwrap();
        println!("{d:#?}");
        assert!(d.thread.is_some());
    }
}
