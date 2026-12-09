use std::borrow::Cow;
use std::time::Duration;

use gif::DisposalMethod;
use gpui_kit::{Bounds, DevicePixels, point, size};

use super::*;

const PALETTE: [u8; 12] = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];

fn gif(width: u16, height: u16, frames: &[gif::Frame]) -> Vec<u8> {
    let mut bytes = vec![];
    let mut encoder = gif::Encoder::new(&mut bytes, width, height, &PALETTE).unwrap();
    for frame in frames {
        encoder.write_frame(frame).unwrap();
    }
    drop(encoder);
    bytes
}

fn solid(width: u16, height: u16, index: u8, delay: u16) -> gif::Frame<'static> {
    gif::Frame {
        width,
        height,
        delay,
        buffer: Cow::Owned(vec![index; usize::from(width) * usize::from(height)]),
        ..gif::Frame::default()
    }
}

fn ms(delay: image::Delay) -> u128 {
    Duration::from(delay).as_millis()
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Bounds<DevicePixels> {
    Bounds::new(
        point(DevicePixels(x), DevicePixels(y)),
        size(DevicePixels(width), DevicePixels(height)),
    )
}

/// Decodes `bytes` both ways and holds the new decoder to the old one's
/// pixels within `tolerance` per channel, to the browser delay clamp, and to dirty regions that cover every
/// changed pixel. Returns the new frames.
fn matches_reference(bytes: &[u8], tolerance: u8) -> Vec<Frame> {
    let format = image::guess_format(bytes).unwrap();
    let expected = reference::frames(bytes, format)
        .unwrap()
        .map(|frame| reference::bgra(frame.unwrap()))
        .collect::<Vec<_>>();
    let actual = frames(bytes, format)
        .unwrap()
        .collect::<Result<Vec<_>>>()
        .unwrap();
    assert_eq!(actual.len(), expected.len());
    let (width, height) = expected[0].buffer().dimensions();
    for (index, (frame, expected)) in actual.iter().zip(&expected).enumerate() {
        let error = frame
            .image
            .buffer()
            .iter()
            .zip(expected.buffer().iter())
            .map(|(a, b)| a.abs_diff(*b))
            .max();
        assert!(
            error <= Some(tolerance),
            "frame {index} is off by {error:?}"
        );
        let old = ms(expected.delay());
        assert_eq!(ms(frame.image.delay()), if old <= 10 { 100 } else { old });
        let Some(previous) = index
            .checked_sub(1)
            .map(|index| actual[index].image.buffer())
        else {
            assert_eq!(frame.dirty, rect(0, 0, width as i32, height as i32));
            continue;
        };
        let dirty = frame.dirty;
        for (x, y, pixel) in frame.image.buffer().enumerate_pixels() {
            let inside = (dirty.left().0..dirty.right().0).contains(&(x as i32))
                && (dirty.top().0..dirty.bottom().0).contains(&(y as i32));
            assert!(
                inside || pixel == previous.get_pixel(x, y),
                "frame {index} changed ({x}, {y}) outside {dirty:?}"
            );
        }
    }
    actual
}

/// A deterministic mix of sub-rectangles, offsets past the canvas edge, local
/// palettes with missing entries, transparency, interlacing and every
/// disposal method, in every order.
#[test]
fn gif_frames_match_the_image_crate() {
    let mut seed = 0x2545_f491_u32;
    let mut next = |bound: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % bound
    };
    let disposals = [
        DisposalMethod::Any,
        DisposalMethod::Keep,
        DisposalMethod::Background,
        DisposalMethod::Previous,
    ];
    let frames = (0..120)
        .map(|_| {
            let (width, height) = (1 + next(12) as u16, 1 + next(10) as u16);
            let local = next(3) == 0;
            gif::Frame {
                left: next(12) as u16,
                top: next(10) as u16,
                width,
                height,
                delay: next(5) as u16,
                dispose: disposals[next(4) as usize],
                transparent: (next(2) == 0).then(|| next(4) as u8),
                interlaced: next(3) == 0,
                // Two local colors leave indices 2 and 3 without an entry.
                palette: local.then(|| vec![9, 99, 199, 40, 30, 20]),
                buffer: Cow::Owned((0..width * height).map(|_| next(4) as u8).collect()),
                ..gif::Frame::default()
            }
        })
        .collect::<Vec<_>>();
    matches_reference(&gif(16, 12, &frames), 0);
}

#[test]
fn gif_dirty_regions_cover_frames_and_their_disposal() {
    let at = |left, top, dispose| gif::Frame {
        left,
        top,
        dispose,
        ..solid(2, 2, 1, 5)
    };
    let frames = [
        solid(8, 8, 0, 5),
        at(1, 1, DisposalMethod::Keep),
        at(4, 4, DisposalMethod::Background),
        at(6, 0, DisposalMethod::Previous),
        at(0, 6, DisposalMethod::Keep),
    ];
    let dirty = matches_reference(&gif(8, 8, &frames), 0)
        .into_iter()
        .map(|frame| frame.dirty)
        .collect::<Vec<_>>();
    assert_eq!(
        dirty,
        [
            rect(0, 0, 8, 8),
            rect(1, 1, 2, 2),
            rect(4, 4, 2, 2),
            rect(4, 0, 4, 6),
            rect(0, 0, 8, 8)
        ]
    );
}

#[test]
fn short_delays_play_like_browsers() {
    let frames = [solid(2, 2, 0, 0), solid(2, 2, 1, 1), solid(2, 2, 2, 2)];
    let delays = matches_reference(&gif(2, 2, &frames), 0)
        .iter()
        .map(|frame| ms(frame.image.delay()))
        .collect::<Vec<_>>();
    assert_eq!(delays, [100, 100, 20]);
}

struct WebpFrame {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    ms: u32,
    dispose: bool,
    blend: bool,
    color: [u8; 4],
}

fn chunk(bytes: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(data);
    if data.len() % 2 == 1 {
        bytes.push(0);
    }
}

/// An animated WebP whose frames are lossless sub-rectangles of one color.
fn webp(width: u32, height: u32, frames: &[WebpFrame]) -> Vec<u8> {
    let u24 = |value: u32| value.to_le_bytes()[..3].to_vec();
    let mut body = vec![];
    // Animation and alpha flags.
    chunk(
        &mut body,
        b"VP8X",
        &[vec![0b1_0010, 0, 0, 0], u24(width - 1), u24(height - 1)].concat(),
    );
    chunk(&mut body, b"ANIM", &[0, 0, 0, 0, 0, 0]);
    for frame in frames {
        let pixels = frame.color.repeat((frame.width * frame.height) as usize);
        let mut still = vec![];
        image_webp::WebPEncoder::new(&mut still)
            .encode(
                &pixels,
                frame.width,
                frame.height,
                image_webp::ColorType::Rgba8,
            )
            .unwrap();
        let header = [
            u24(frame.left / 2),
            u24(frame.top / 2),
            u24(frame.width - 1),
            u24(frame.height - 1),
            u24(frame.ms),
            vec![u8::from(!frame.blend) << 1 | u8::from(frame.dispose)],
        ];
        chunk(
            &mut body,
            b"ANMF",
            &[header.concat(), still[12..].to_vec()].concat(),
        );
    }
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(body.len() as u32 + 4).to_le_bytes());
    bytes.extend_from_slice(b"WEBP");
    bytes.extend_from_slice(&body);
    bytes
}

#[test]
fn webp_frames_match_the_image_crate() {
    let frame = |left, top, width, height, ms, dispose, blend, color| WebpFrame {
        left,
        top,
        width,
        height,
        ms,
        dispose,
        blend,
        color,
    };
    let frames = [
        frame(0, 0, 8, 6, 0, false, true, [200, 10, 10, 255]),
        frame(2, 2, 4, 2, 10, true, true, [10, 200, 10, 128]),
        frame(4, 0, 4, 4, 40, false, false, [10, 10, 200, 0]),
        frame(0, 4, 2, 2, 70, true, true, [90, 90, 90, 255]),
        frame(6, 4, 2, 2, 70, false, true, [1, 2, 3, 255]),
    ];
    // image-webp's blending rounds even opaque pixels down by one; libwebp keeps them.
    let decoded = matches_reference(&webp(8, 6, &frames), 1);
    assert_eq!(
        &decoded[0].image.buffer().as_raw()[..4],
        &[10, 10, 200, 255]
    );
    let dirty = decoded.iter().map(|frame| frame.dirty).collect::<Vec<_>>();
    assert_eq!(
        dirty,
        [
            rect(0, 0, 8, 6),
            rect(2, 2, 4, 2),
            rect(2, 0, 6, 4),
            rect(0, 4, 2, 2),
            rect(0, 4, 8, 2)
        ]
    );
    let delays = decoded
        .iter()
        .map(|frame| ms(frame.image.delay()))
        .collect::<Vec<_>>();
    assert_eq!(delays, [100, 100, 40, 70, 70]);
}

#[test]
fn small_animation_keeps_both_frames_and_their_delays() {
    let bytes = gif(2, 2, &[solid(2, 2, 0, 1), solid(2, 2, 1, 2)]);
    play(&bytes, false, |output| {
        let Output::Cached(image) = output else {
            panic!("expected cached playback")
        };
        assert_eq!(image.frame_count(), 2);
        assert_eq!(&image.as_bytes(1).unwrap()[..4], &[0, 255, 0, 255]);
        assert_eq!(image.delay(0).numer_denom_ms(), (100, 1));
        assert_eq!(image.delay(1).numer_denom_ms(), (20, 1));
        false
    })
    .unwrap();
}

#[test]
fn large_animation_loops_in_order_and_stops_on_demand() {
    let bytes = gif(730, 730, &[solid(730, 730, 0, 2), solid(730, 730, 2, 2)]);
    let mut frames = vec![];
    play(&bytes, false, |output| {
        let Output::Frame { image, dirty } = output else {
            panic!("expected streaming playback")
        };
        assert_eq!(image.frame_count(), 1);
        frames.push((image.as_bytes(0).unwrap()[..4].to_vec(), dirty));
        frames.len() < 3
    })
    .unwrap();
    let red = vec![0, 0, 255, 255];
    let full = rect(0, 0, 730, 730);
    assert_eq!(
        frames,
        [
            (red.clone(), full),
            (vec![255, 0, 0, 255], full),
            (red, full)
        ]
    );
    play(&bytes, true, |output| {
        let Output::Cached(image) = output else {
            panic!("expected a still")
        };
        assert_eq!(image.frame_count(), 1);
        false
    })
    .unwrap();
}
