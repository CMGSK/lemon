//! 7TV emotes, through its v4 API: names ranked by how many channels use
//! them, emote and emote set links, and the CDN files to import.

use std::cmp::Reverse;
use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use fluxer_client::{Error, Result};

const API: &str = "https://7tv.io/v4/gql";
const CDN: &str = "https://cdn.7tv.app/emote/";
const FIELDS: &str = "id defaultName flags { animated }
    owner { mainConnection { platformDisplayName } }
    scores { topAllTime trendingWeek }
    images { url mime size height frameCount }";
/// How many matches 7TV ranks for us. A page costs one search however long
/// it is, and 7TV orders it by name relevance as much as by use.
const CANDIDATES: u32 = 100;
/// How many of the best we show.
const SHOWN: usize = 30;

/// How a name search ranks its results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    /// The most channels ever.
    #[default]
    Top,
    /// The most new channels this week.
    Trending,
}

impl Sort {
    fn key(self) -> &'static str {
        match self {
            Self::Top => "TOP_ALL_TIME",
            Self::Trending => "TRENDING_WEEKLY",
        }
    }

    fn rank(self, scores: &Scores) -> (u64, u64) {
        match self {
            Self::Top => (scores.top_all_time, 0),
            Self::Trending => (scores.trending_week, scores.top_all_time),
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Emote {
    pub id: String,
    #[serde(rename = "defaultName")]
    pub name: String,
    flags: Flags,
    owner: Option<User>,
    scores: Scores,
    images: Vec<Image>,
}

#[derive(Clone, Deserialize)]
struct Flags {
    animated: bool,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    main_connection: Option<Connection>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    platform_display_name: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scores {
    top_all_time: u64,
    trending_week: u64,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Image {
    url: String,
    mime: String,
    size: usize,
    height: u32,
    frame_count: u32,
}

#[derive(Deserialize)]
struct SetItem {
    alias: String,
    emote: Option<Emote>,
}

fn invalid(message: &str) -> Error {
    Error::EmojiImport(message.into())
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()?)
}

pub(crate) async fn lookup(query: &str, sort: Sort) -> Result<Vec<Emote>> {
    if query.is_empty() {
        return Err(invalid("Enter an emote name or paste a 7TV link."));
    }
    if query.contains("://") {
        return lookup_link(query).await;
    }
    let query_text = format!(
        "query($name: String!, $sort: SortBy!, $perPage: Int!) {{ emotes {{
            search(query: $name, page: 1, perPage: $perPage,
                   sort: {{ sortBy: $sort, order: DESCENDING }}) {{ items {{ {FIELDS} }} }}
        }} }}"
    );
    let variables = json!({ "name": query, "sort": sort.key(), "perPage": CANDIDATES });
    let mut emotes: Vec<Emote> = gql(&query_text, variables, "/data/emotes/search/items").await?;
    emotes.sort_by_key(|emote| Reverse(sort.rank(&emote.scores)));
    emotes.truncate(SHOWN);
    Ok(emotes)
}

async fn lookup_link(link: &str) -> Result<Vec<Emote>> {
    let not_link = || invalid("Paste a 7TV emote or emote set link.");
    let url = Url::parse(link).map_err(|_| not_link())?;
    let host = url.host_str().unwrap_or_default();
    if url.scheme() != "https" || !matches!(host.trim_start_matches("www."), "7tv.app" | "7tv.io") {
        return Err(not_link());
    }
    let parts: Vec<_> = url.path().trim_end_matches('/').split('/').collect();
    let [_, kind @ ("emotes" | "emote-sets"), id] = parts.as_slice() else {
        return Err(not_link());
    };
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(invalid("The 7TV link has an invalid ID."));
    }
    let variables = json!({ "id": id });
    if *kind == "emotes" {
        let query = format!("query($id: Id!) {{ emotes {{ emote(id: $id) {{ {FIELDS} }} }} }}");
        return Ok(vec![gql(&query, variables, "/data/emotes/emote").await?]);
    }
    let query = format!(
        "query($id: Id!) {{ emoteSets {{ emoteSet(id: $id) {{
            emotes(page: 1, perPage: 1000) {{ items {{ alias emote {{ {FIELDS} }} }} }}
        }} }} }}"
    );
    let items: Vec<SetItem> =
        gql(&query, variables, "/data/emoteSets/emoteSet/emotes/items").await?;
    Ok(items
        .into_iter()
        .filter_map(|item| {
            let mut emote = item.emote?;
            emote.name = item.alias;
            Some(emote)
        })
        .collect())
}

/// Runs a GraphQL query and reads the value at `pointer`, or says why 7TV
/// had none.
async fn gql<T: DeserializeOwned>(query: &str, variables: Value, pointer: &str) -> Result<T> {
    let mut response: Value = client()?
        .post(API)
        .json(&json!({ "query": query, "variables": variables }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    match response.pointer_mut(pointer).map(Value::take) {
        Some(value) if !value.is_null() => serde_json::from_value(value)
            .map_err(|_| invalid("7TV returned something unexpected. Try again.")),
        _ => Err(failure(&response)),
    }
}

/// Why 7TV answered without results, in words for the person searching.
fn failure(response: &Value) -> Error {
    let Some(errors) = response["errors"].as_array().filter(|e| !e.is_empty()) else {
        return invalid("7TV has no emote or set at that link.");
    };
    let limited = errors.iter().find(|error| {
        error.pointer("/extensions/code").and_then(Value::as_str) == Some("RATE_LIMIT_EXCEEDED")
    });
    let Some(limited) = limited else {
        return invalid("7TV search is unavailable. Try again.");
    };
    match limited
        .pointer("/extensions/headers/x-ratelimit-search-reset")
        .and_then(Value::as_str)
        .and_then(|seconds| seconds.parse::<u32>().ok())
    {
        Some(seconds) => invalid(&format!(
            "7TV allows only so many searches a minute. Try again in {seconds}s."
        )),
        None => invalid("7TV allows only so many searches a minute. Try again shortly."),
    }
}

impl Emote {
    pub fn animated(&self) -> bool {
        self.flags.animated
    }

    pub fn owner(&self) -> Option<&str> {
        let connection = self.owner.as_ref()?.main_connection.as_ref()?;
        Some(&connection.platform_display_name)
    }

    /// About how many channels use it.
    pub fn channels(&self) -> u64 {
        self.scores.top_all_time
    }

    /// CDN files of a format, moving or still.
    fn files(&self, mime: &str, moving: bool) -> impl Iterator<Item = &Image> {
        self.images.iter().filter(move |image| {
            image.mime == mime && image.url.starts_with(CDN) && (image.frame_count > 1) == moving
        })
    }

    pub fn thumbnail(&self) -> Option<String> {
        let file = self
            .files("image/webp", false)
            .min_by_key(|file| file.height)?;
        Some(file.url.clone())
    }

    /// The smallest variant that stays sharp at emoji size on a HiDPI screen,
    /// or the largest one when none is that tall. Moving for animated emotes.
    pub fn animation(&self) -> Option<String> {
        let files = || self.files("image/webp", self.animated());
        let file = files()
            .filter(|file| file.height >= 64)
            .min_by_key(|file| file.height)
            .or_else(|| files().max_by_key(|file| file.height))?;
        Some(file.url.clone())
    }

    pub async fn download(&self, limit: usize) -> Result<(&'static str, Vec<u8>)> {
        let mime = if self.animated() {
            "image/gif"
        } else {
            "image/webp"
        };
        let file = self
            .files(mime, self.animated())
            .filter(|file| file.size <= limit)
            .max_by_key(|file| file.height)
            .ok_or_else(|| {
                invalid("No compatible 7TV image fits this server’s emoji size limit.")
            })?;
        let mut response = client()?.get(&file.url).send().await?.error_for_status()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if bytes.len().saturating_add(chunk.len()) > limit {
                return Err(invalid(
                    "The 7TV image exceeds this server’s emoji size limit.",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((mime, bytes))
    }
}
