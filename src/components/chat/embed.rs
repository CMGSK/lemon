use std::sync::Arc;

use gpui_kit::SharedString;

use super::clip::{Clip, Playback};
use super::picture::{Frame, Picture, Source};
use super::timeline::time_label;
use fluxer_model::{Embed, EmbedAuthor, EmbedField, EmbedKind, EmbedMedia};
use lemon_components::markup::{Document, Reader, Rich, inline, link};

/// The attachment box, so a link to a picture shows like the picture.
const MEDIA: Frame = Frame::Fit(400, 300);
/// The card's 432px less 12px of padding each side: media sits inside the
/// padding.
const CARD_WIDTH: u32 = 408;
const CARD_MEDIA: Frame = Frame::Fit(CARD_WIDTH, 340);
/// Gallery cells sit 2px apart.
const GALLERY_CELL: Frame = Frame::Fill((CARD_WIDTH - 2) / 2, 160);
const GALLERY_WIDE: Frame = Frame::Fill(CARD_WIDTH, 220);
const GALLERY_MAX: usize = 10;
const THUMBNAIL: Frame = Frame::Fill(80, 80);
/// Fluxer shows a thumbnail beside the text below this width, and as the
/// card's picture above it.
const SMALL_THUMBNAIL: u32 = 300;
const AUTHOR_ICON: Frame = Frame::Fill(20, 20);
const FOOTER_ICON: Frame = Frame::Fill(16, 16);
const INLINE_FIELDS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum EmbedView {
    /// A link that is only a picture, shown as one.
    Media(Picture),
    /// A gifv without text, looping in place.
    Clip(Clip),
    Card(Arc<Card>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub url: Option<SharedString>,
    pub site: Option<Site>,
    pub author: Option<Byline>,
    pub title: Option<SharedString>,
    pub description: Document,
    /// Rows of fields, several to a row when they are inline.
    pub fields: Vec<Vec<Field>>,
    pub thumbnail: Option<Picture>,
    pub media: Option<CardMedia>,
    pub footer: Option<Footer>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub name: SharedString,
    pub url: Option<SharedString>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Byline {
    pub name: SharedString,
    pub url: Option<SharedString>,
    pub icon: Option<Picture>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: Rich,
    pub value: Rich,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CardMedia {
    Picture(Picture),
    Clip(Clip),
    /// A video only its page can play: a still that opens `url`.
    External {
        still: Picture,
        url: SharedString,
    },
    Gallery(Vec<Picture>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Footer {
    pub text: SharedString,
    pub icon: Option<Picture>,
    pub time: Option<SharedString>,
}

/// What a message's embeds show. Embeds that repeat an earlier one's URL
/// are the rest of its gallery, as fxtwitter sends a post's pictures.
pub fn views(embeds: &[Embed]) -> Vec<EmbedView> {
    embeds
        .iter()
        .enumerate()
        .filter(|(index, embed)| {
            let earlier = &embeds[..*index];
            !earlier.iter().any(|other| same_url(other, embed))
        })
        .filter_map(|(index, embed)| {
            let siblings = embeds[index + 1..]
                .iter()
                .filter(|other| same_url(other, embed));
            view(embed, siblings)
        })
        .collect()
}

/// How many `EmbedView`s [`views`] would produce, without parsing markdown or
/// allocating cards.
pub fn view_count(embeds: &[Embed]) -> usize {
    embeds
        .iter()
        .enumerate()
        .filter(|(index, embed)| !embeds[..*index].iter().any(|other| same_url(other, embed)))
        .filter(|(_, embed)| {
            if has_text(embed) {
                return true;
            }
            match media_only(embed) {
                Some(media) => picture(media, MEDIA).is_some(),
                None => embed.video.is_some(),
            }
        })
        .count()
}

/// Whether `content` is just a link whose embed shows it as a picture, so
/// the link itself need not show.
pub fn replaces_text(content: &str, embeds: &[Embed]) -> bool {
    let content = content.trim();
    if link::bare(content, None) != Some(content.len()) {
        return false;
    }
    embeds
        .iter()
        .find(|embed| embed.url.as_deref().map(normalized) == Some(normalized(content)))
        .is_some_and(|embed| media_only(embed).is_some())
}

impl EmbedView {
    pub fn animates(&self) -> bool {
        let loops = |clip: &Clip| clip.mode == Playback::Loop;
        let pictures: Vec<&Picture> = match self {
            Self::Media(picture) => vec![picture],
            Self::Clip(clip) => return loops(clip),
            Self::Card(card) => match &card.media {
                Some(CardMedia::Picture(picture)) => vec![picture],
                Some(CardMedia::Clip(clip)) if loops(clip) => return true,
                Some(CardMedia::Clip(_)) => Vec::new(),
                Some(CardMedia::External { still, .. }) => vec![still],
                Some(CardMedia::Gallery(pictures)) => pictures.iter().collect(),
                None => Vec::new(),
            }
            .into_iter()
            .chain(&card.thumbnail)
            .collect(),
        };
        pictures.iter().any(|picture| picture.animated)
    }
}

fn view<'a>(embed: &'a Embed, siblings: impl Iterator<Item = &'a Embed>) -> Option<EmbedView> {
    if !has_text(embed) {
        if let Some(media) = media_only(embed) {
            let still = picture(media, MEDIA)?;
            return Some(match &embed.video {
                Some(video) => EmbedView::Clip(clip(embed, video, still, Playback::Loop)),
                None => EmbedView::Media(still),
            });
        }
        embed.video.as_ref()?;
    }
    Some(EmbedView::Card(Arc::new(card(embed, siblings))))
}

/// Fluxer's `hasRichEmbedContent`.
fn has_text(embed: &Embed) -> bool {
    let named = |author: &Option<EmbedAuthor>| author.as_ref().is_some_and(|a| !a.name.is_empty());
    embed.title.is_some()
        || embed.description.is_some()
        || named(&embed.author)
        || embed.footer.is_some()
        || !embed.fields.is_empty()
        || (named(&embed.provider) && embed.kind != EmbedKind::Gifv)
}

/// The picture an embed without text stands for, if it is one: a gifv's
/// thumbnail loops like the video does.
fn media_only(embed: &Embed) -> Option<&EmbedMedia> {
    if has_text(embed) || (embed.video.is_some() && embed.kind != EmbedKind::Gifv) {
        return None;
    }
    match embed.kind {
        EmbedKind::Gifv => embed.thumbnail.as_ref().or(embed.image.as_ref()),
        _ => embed.image.as_ref().or(embed.thumbnail.as_ref()),
    }
}

fn card<'a>(embed: &'a Embed, siblings: impl Iterator<Item = &'a Embed>) -> Card {
    let url = embed.url.as_deref();
    let site = embed
        .provider
        .as_ref()
        .filter(|provider| !provider.name.is_empty())
        .map(|provider| Site {
            name: provider.name.clone().into(),
            url: provider.url.clone().map(Into::into),
        });
    let author = embed
        .author
        .as_ref()
        .filter(|author| !author.name.is_empty())
        .map(|author| Byline {
            name: author.name.clone().into(),
            url: author.url.clone().map(Into::into),
            icon: icon(&author.icon_url, &author.proxy_icon_url, AUTHOR_ICON),
        });
    let time = embed.timestamp.map(time_label);
    let footer = match &embed.footer {
        Some(footer) => Some(Footer {
            text: footer.text.clone().into(),
            icon: icon(&footer.icon_url, &footer.proxy_icon_url, FOOTER_ICON),
            time,
        }),
        None => time.is_some().then(|| Footer {
            time,
            ..Footer::default()
        }),
    };
    let (thumbnail, media) = media(embed, siblings);
    Card {
        url: url.map(|url| url.to_owned().into()),
        site,
        author,
        title: embed.title.clone().map(Into::into),
        description: embed
            .description
            .as_deref()
            .map(|text| Document::new(text, &Reader::local()))
            .unwrap_or_default(),
        fields: fields(&embed.fields),
        thumbnail,
        media,
        footer,
    }
}

/// Fluxer's `RichEmbed`: a video wins, then a gallery, then the image, and
/// a thumbnail sits beside the text when it is small.
fn media<'a>(
    embed: &'a Embed,
    siblings: impl Iterator<Item = &'a Embed>,
) -> (Option<Picture>, Option<CardMedia>) {
    if let Some(video) = &embed.video {
        let gifv = embed.kind == EmbedKind::Gifv;
        let playable = gifv || playable(video);
        let still = match embed.thumbnail.as_ref().or(embed.image.as_ref()) {
            Some(still) => picture(still, CARD_MEDIA),
            None if playable => video_still(video, CARD_MEDIA),
            None => None,
        };
        let media = still.map(|still| match playable {
            true => {
                let mode = if gifv {
                    Playback::Loop
                } else {
                    Playback::Watch
                };
                CardMedia::Clip(clip(embed, video, still, mode))
            }
            false => CardMedia::External {
                still,
                url: embed.url.as_deref().unwrap_or(&video.url).to_owned().into(),
            },
        });
        return (None, media);
    }

    let mut gallery: Vec<&EmbedMedia> = Vec::new();
    let candidates = std::iter::once(embed)
        .chain(siblings)
        .filter_map(|embed| embed.image.as_ref().or(embed.thumbnail.as_ref()));
    for candidate in candidates {
        if gallery.len() < GALLERY_MAX && !gallery.iter().any(|seen| seen.url == candidate.url) {
            gallery.push(candidate);
        }
    }
    if gallery.len() > 1 {
        let wide = gallery.len() % 2 == 1;
        let cells = gallery
            .iter()
            .enumerate()
            .filter_map(|(index, media)| {
                picture(
                    media,
                    if wide && index == 0 {
                        GALLERY_WIDE
                    } else {
                        GALLERY_CELL
                    },
                )
            })
            .collect();
        return (None, Some(CardMedia::Gallery(cells)));
    }

    if let Some(image) = &embed.image {
        return (None, picture(image, CARD_MEDIA).map(CardMedia::Picture));
    }
    let Some(thumbnail) = &embed.thumbnail else {
        return (None, None);
    };
    let small = thumbnail.width.is_some_and(|width| width < SMALL_THUMBNAIL);
    match embed.kind == EmbedKind::Rich || small {
        true => (picture(thumbnail, THUMBNAIL), None),
        false => (None, picture(thumbnail, CARD_MEDIA).map(CardMedia::Picture)),
    }
}

fn fields(fields: &[EmbedField]) -> Vec<Vec<Field>> {
    let mut rows: Vec<Vec<Field>> = Vec::new();
    let mut row_inline = false;
    for field in fields {
        let shown = Field {
            name: inline(&field.name),
            value: inline(&field.value),
        };
        match rows.last_mut() {
            Some(row) if field.inline && row_inline && row.len() < INLINE_FIELDS => row.push(shown),
            _ => rows.push(vec![shown]),
        }
        row_inline = field.inline;
    }
    rows
}

fn picture(media: &EmbedMedia, frame: Frame) -> Option<Picture> {
    Picture::new(source(media), frame)
}

fn video_still(video: &EmbedMedia, frame: Frame) -> Option<Picture> {
    Picture::of_video(source(video), frame)
}

fn source(media: &EmbedMedia) -> Source<'_> {
    let name = media.url.rsplit('/').next().unwrap_or_default();
    Source {
        name: name.split(['?', '#']).next().unwrap_or(name),
        proxy_url: media.proxy_url.as_deref(),
        url: Some(&media.url),
        width: media.width,
        height: media.height,
        animated: media.is_animated(),
    }
}

/// Whether `video` is a media file rather than a page to embed. Fluxer
/// proxies YouTube's player page too, but gives it no content type.
fn playable(video: &EmbedMedia) -> bool {
    video
        .content_type
        .as_deref()
        .is_some_and(|kind| kind.starts_with("video/"))
}

fn clip(embed: &Embed, video: &EmbedMedia, still: Picture, mode: Playback) -> Clip {
    Clip {
        url: video
            .proxy_url
            .as_deref()
            .unwrap_or(&video.url)
            .to_owned()
            .into(),
        still,
        mode,
        page: embed.url.clone().map(Into::into),
    }
}

fn icon(url: &Option<String>, proxy_url: &Option<String>, frame: Frame) -> Option<Picture> {
    Picture::new(
        Source {
            name: "",
            proxy_url: proxy_url.as_deref(),
            url: url.as_deref(),
            width: None,
            height: None,
            animated: false,
        },
        frame,
    )
}

fn same_url(a: &Embed, b: &Embed) -> bool {
    match (a.url.as_deref(), b.url.as_deref()) {
        (Some(a), Some(b)) => normalized(a) == normalized(b),
        _ => false,
    }
}

fn normalized(url: &str) -> &str {
    url.strip_suffix('/').unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use lemon_components::markup::SpanKind;

    fn embeds(value: serde_json::Value) -> Vec<Embed> {
        serde_json::from_value(value).expect("embeds")
    }

    fn card(view: &EmbedView) -> &Card {
        match view {
            EmbedView::Card(card) => card,
            EmbedView::Media(_) | EmbedView::Clip(_) => panic!("expected a card"),
        }
    }

    /// A post with two pictures, as fxtwitter sends it.
    fn fxtwitter() -> serde_json::Value {
        let post = "https://x.com/ann/status/1";
        json!([
            {
                "type": "rich", "url": post, "color": 0x1d9bf0,
                "timestamp": "2026-01-01T10:00:00Z",
                "author": {
                    "name": "Ann (@ann)", "url": "https://x.com/ann",
                    "icon_url": "https://pbs.test/ann.jpg",
                    "proxy_icon_url": "https://media.test/ann.jpg",
                },
                "description": "Four more years\\. [t.co/bAJE6Vom](http://t.co/bAJE6Vom)\n\n\
                    **[💬](https://x.com/ann/status/1) 47\\.0K**",
                "footer": {"text": "FxTwitter", "icon_url": null, "proxy_icon_url": null},
                "image": {
                    "url": "https://pbs.test/1.jpg", "proxy_url": "https://media.test/1.jpg",
                    "width": 1200, "height": 800,
                },
                "fields": null, "children": null,
            },
            {
                "type": "rich", "url": format!("{post}/"),
                "image": {
                    "url": "https://pbs.test/2.jpg", "proxy_url": "https://media.test/2.jpg",
                    "width": 800, "height": 800,
                },
            },
        ])
    }

    #[test]
    fn an_fxtwitter_post_becomes_one_card_with_a_gallery() {
        let views = views(&embeds(fxtwitter()));

        assert_eq!(views.len(), 1);
        let card = card(&views[0]);
        assert_eq!(card.url.as_deref(), Some("https://x.com/ann/status/1"));
        // No provider: the link above the card already names the site.
        assert_eq!(card.site, None);
        let author = card.author.as_ref().expect("author");
        assert_eq!(
            (author.name.as_ref(), author.url.as_deref()),
            ("Ann (@ann)", Some("https://x.com/ann"))
        );
        assert_eq!(
            author
                .icon
                .as_ref()
                .map(|icon| icon.thumbnail(2., false))
                .as_deref(),
            Some("https://media.test/ann.jpg?format=webp&width=40&height=40&animated=false")
        );
        assert_eq!(card.title, None);

        let description = card.description.paragraph().expect("one paragraph");
        assert_eq!(
            description.text,
            "Four more years. t.co/bAJE6Vom\n\n💬 47.0K"
        );
        assert!(
            description
                .spans
                .iter()
                .any(|span| span.kind == SpanKind::Bold)
        );

        let Some(CardMedia::Gallery(gallery)) = &card.media else {
            panic!("expected a gallery: {:?}", card.media);
        };
        let stills: Vec<_> = gallery
            .iter()
            .map(|picture| picture.thumbnail(2., false).to_string())
            .collect();
        assert_eq!(
            stills,
            [
                "https://media.test/1.jpg?format=webp&width=480&height=320&animated=false",
                "https://media.test/2.jpg?format=webp&width=406&height=406&animated=false",
            ]
        );
        assert_eq!(card.thumbnail, None);

        let footer = card.footer.as_ref().expect("footer");
        assert_eq!(footer.text, "FxTwitter");
        assert_eq!(footer.icon, None);
        let sent = "2026-01-01T10:00:00Z".parse().expect("timestamp");
        assert_eq!(footer.time, Some(time_label(sent)));
    }

    #[test]
    fn a_gifv_link_loops_its_video_in_place() {
        let embeds = embeds(json!([{
            "type": "gifv", "url": "https://tenor.test/view/cat-1",
            "provider": {"name": "Tenor", "url": "https://tenor.test"},
            "thumbnail": {
                "url": "https://cdn.tenor.test/cat.gif", "proxy_url": "https://media.test/cat",
                "width": 498, "height": 280, "flags": 32,
            },
            "video": {"url": "https://cdn.tenor.test/cat.mp4", "width": 498, "height": 280},
        }]));

        let views = views(&embeds);
        let [EmbedView::Clip(clip)] = views.as_slice() else {
            panic!("expected one clip: {views:?}");
        };
        assert_eq!(clip.mode, Playback::Loop);
        assert_eq!(clip.url, "https://cdn.tenor.test/cat.mp4");
        assert_eq!(
            clip.still.size,
            gpui_kit::size(gpui_kit::px(400.), gpui_kit::px(225.))
        );
        assert_eq!(
            clip.still.thumbnail(2., true),
            "https://media.test/cat?width=400&height=225&animated=true"
        );
        assert!(views[0].animates());
        assert!(replaces_text(" https://tenor.test/view/cat-1/ ", &embeds));
        assert!(!replaces_text(
            "look https://tenor.test/view/cat-1",
            &embeds
        ));
    }

    #[test]
    fn repeated_links_show_once() {
        let embeds = embeds(json!([
            {"type": "link", "url": "https://a.test/post", "title": "Post"},
            {"type": "link", "url": "https://a.test/post/", "title": "Post"},
            {"type": "link", "url": "https://b.test", "title": "Other"},
        ]));

        let titles: Vec<_> = views(&embeds)
            .iter()
            .map(|view| card(view).title.clone())
            .collect();
        assert_eq!(titles, [Some("Post".into()), Some("Other".into())]);
        assert!(!replaces_text("https://a.test/post", &embeds));
    }

    #[test]
    fn a_video_page_is_a_card_with_a_still_to_open() {
        let embeds = embeds(json!([{
            "type": "video", "url": "https://yt.test/watch?v=1",
            "thumbnail": {"url": "https://i.yt.test/1.jpg", "width": 1280, "height": 720},
            "video": {
                "url": "https://www.yt.test/embed/1",
                "proxy_url": "https://media.test/https/www.yt.test/embed/1",
            },
        }]));

        let views = views(&embeds);
        let card = card(&views[0]);
        let Some(CardMedia::External { still, url }) = &card.media else {
            panic!("expected a video to open: {:?}", card.media);
        };
        assert_eq!(url, "https://yt.test/watch?v=1");
        assert_eq!(still.thumbnail(1., false), "https://i.yt.test/1.jpg");
        assert!(!views[0].animates());
        assert!(!replaces_text("https://yt.test/watch?v=1", &embeds));
    }

    #[test]
    fn a_proxied_video_file_plays_in_its_card() {
        let post = "https://x.com/ann/status/2";
        let embeds = embeds(json!([{
            "type": "rich", "url": post, "description": "watch this",
            "author": {"name": "Ann (@ann)"},
            "thumbnail": {
                "url": "https://pbs.test/2.jpg", "proxy_url": "https://media.test/2.jpg",
                "width": 1280, "height": 720,
            },
            "video": {
                "url": "https://video.test/2.mp4", "proxy_url": "https://media.test/2.mp4",
                "width": 1280, "height": 720, "content_type": "video/mp4",
            },
        }]));

        let views = views(&embeds);
        let Some(CardMedia::Clip(clip)) = &card(&views[0]).media else {
            panic!("expected a clip: {views:?}");
        };
        assert_eq!(clip.mode, Playback::Watch);
        assert_eq!(clip.url, "https://media.test/2.mp4");
        assert_eq!(clip.page.as_deref(), Some(post));
        assert_eq!(
            clip.still.thumbnail(2., false),
            "https://media.test/2.jpg?format=webp&width=816&height=458&animated=false"
        );
        assert!(!views[0].animates());
    }

    #[test]
    fn small_thumbnails_sit_beside_the_text() {
        let embeds = embeds(json!([
            {
                "type": "link", "url": "https://a.test", "title": "Small",
                "thumbnail": {"url": "https://a.test/s.png", "width": 120, "height": 120},
            },
            {
                "type": "article", "url": "https://b.test", "title": "Large",
                "thumbnail": {"url": "https://b.test/l.png", "width": 1200, "height": 600},
            },
        ]));

        let views = views(&embeds);
        let (small, large) = (card(&views[0]), card(&views[1]));
        assert!(small.thumbnail.is_some() && small.media.is_none());
        assert!(large.thumbnail.is_none());
        assert!(matches!(large.media, Some(CardMedia::Picture(_))));
    }

    #[test]
    fn inline_fields_share_rows_of_three() {
        let field =
            |name: &str, inline: bool| json!({"name": name, "value": "v", "inline": inline});
        let embeds = embeds(json!([{
            "type": "rich", "title": "Stats",
            "fields": [
                field("a", true), field("b", true), field("c", true), field("d", true),
                field("e", false), field("f", true),
            ],
        }]));

        let views = views(&embeds);
        let rows: Vec<Vec<&str>> = card(&views[0])
            .fields
            .iter()
            .map(|row| row.iter().map(|field| field.name.text.as_ref()).collect())
            .collect();
        assert_eq!(rows, [vec!["a", "b", "c"], vec!["d"], vec!["e"], vec!["f"]]);
    }
}
