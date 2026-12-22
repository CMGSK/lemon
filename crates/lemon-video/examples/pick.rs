use std::time::Instant;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let began = Instant::now();
    let sources = lemon_video::sources()?;
    println!(
        "{} windows, {} screens in {:.1?}",
        sources.windows.len(),
        sources.screens.len(),
        began.elapsed()
    );
    let began = Instant::now();
    let shots = sources
        .windows
        .into_iter()
        .chain(sources.screens)
        .map(|source| {
            tokio::spawn(async move {
                let one = Instant::now();
                let picture = lemon_video::snapshot(source.target.clone(), 480).await;
                (source.detail, picture, one.elapsed())
            })
        });
    for shot in futures::future::join_all(shots).await {
        let (name, picture, took) = shot?;
        match picture {
            Some(picture) => {
                let shades: std::collections::HashSet<_> = picture.pixels().map(|p| p.0).collect();
                println!(
                    "{name}: {}x{}, {} colours, {took:.0?}",
                    picture.width(),
                    picture.height(),
                    shades.len()
                );
            }
            None => println!("{name}: no picture after {took:.0?}"),
        }
    }
    println!("all previews in {:.0?}", began.elapsed());
    for name in std::env::args().skip(1) {
        hold(&name).await?;
    }
    lemon_video::end_casts().await;
    Ok(())
}

async fn hold(name: &str) -> anyhow::Result<()> {
    use lemon_video::{CaptureEvent, Encoder, FrameRate, Resolution, ScreenCapture, ShareSettings};

    let sources = lemon_video::sources()?;
    let source = sources
        .windows
        .into_iter()
        .chain(sources.screens)
        .find(|source| source.detail == name)
        .ok_or_else(|| anyhow::anyhow!("{name} isn't open"))?;
    let (_settings, settings) = tokio::sync::watch::channel(ShareSettings {
        resolution: Resolution::P1080,
        frame_rate: FrameRate::Fps60,
        encoder: Encoder::Av1,
        limits: fluxer_model::ShareLimits {
            bitrate: 12_000_000,
            height: 2160,
            fps: 120,
        },
    });
    let (_capture, mut events) = ScreenCapture::start(settings, source.target);
    let Some(CaptureEvent::Started(_, video)) = events.recv().await else {
        anyhow::bail!("{name} ended before its first frame");
    };
    let mut frames = video.subscribe();
    let (began, mut count) = (Instant::now(), 0);
    let mut gpu = false;
    while began.elapsed().as_secs() < 4 {
        if tokio::time::timeout(std::time::Duration::from_millis(500), frames.changed())
            .await
            .is_ok()
        {
            count += 1;
            gpu = frames
                .borrow_and_update()
                .as_ref()
                .is_some_and(|frame| matches!(frame.data, lemon_video::FrameData::Gpu { .. }));
        }
    }
    println!("{name}: {count} frames in 4 s, gpu={gpu}");
    Ok(())
}
