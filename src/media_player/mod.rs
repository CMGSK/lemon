//! Plays a video or gifv in place, drawing its frames into a texture.

mod frame;
mod pipeline;
mod player;
mod sound;
mod state;

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::*;

pub use pipeline::available;
pub use sound::Sound;
pub use state::{Playback, PlayerState};

use frame::Frame;
use pipeline::{AudioOut, Options, Signal};
use player::Player;
use state::Event;

const POLL: Duration = Duration::from_millis(250);
/// The longest side a frame is scaled to. Each frame is copied on the CPU,
/// and few clips carry more than this.
const LONGEST: f32 = 1920.;

/// One clip's player. Frames are sized for the display showing the clip.
pub struct MediaPlayer {
    player: Player,
    playback: Playback,
    /// The newest frame, until it is painted.
    frame: Option<Frame>,
    screen: Screen,
    clock: Option<Task<()>>,
    /// Whether to play on once the seek track is let go.
    resume_after_scrub: bool,
    _signals: Task<()>,
}

/// What the frames are painted from.
#[derive(Default)]
enum Screen {
    #[default]
    Blank,
    /// Uploaded in place on each frame.
    Texture {
        texture: DynamicTexture,
        size: (u32, u32),
        window: AnyWindowHandle,
    },
    /// A new image per frame, where the renderer has no dynamic textures.
    Image(Arc<RenderImage>),
}

/// The watched clip, paused when another starts.
#[derive(Default)]
struct Watching(Option<WeakEntity<MediaPlayer>>);

impl Global for Watching {}

impl MediaPlayer {
    pub fn new(
        url: &str,
        playback: Playback,
        shown: Size<Pixels>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = Options {
            playback,
            size: frame_size(shown, scale),
            audio: AudioOut::Speakers,
        };
        let sound = cx.try_global::<Sound>().copied().unwrap_or_default();
        let (player, mut signals) = Player::new(url.to_owned(), options, sound);
        let receive = cx.spawn(async move |this, cx| {
            while let Some(signal) = signals.next().await {
                if this
                    .update(cx, |this, cx| this.receive(signal, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        cx.on_release(|this, cx| this.clear_screen(cx)).detach();
        Self {
            player,
            playback,
            frame: None,
            screen: Screen::Blank,
            clock: None,
            resume_after_scrub: false,
            _signals: receive,
        }
    }

    pub fn state(&self) -> &PlayerState {
        self.player.state()
    }

    /// Whether a frame has arrived to show.
    pub fn has_frame(&self) -> bool {
        self.frame.is_some() || !matches!(self.screen, Screen::Blank)
    }

    pub fn sound(&self) -> Sound {
        self.player.sound()
    }

    /// Starts or resumes; a watched clip pauses the one watched before it.
    pub fn play(&mut self, cx: &mut Context<Self>) {
        if self.playback == Playback::Watch {
            let this = cx.entity().downgrade();
            let previous = cx.default_global::<Watching>().0.replace(this);
            let previous = previous
                .and_then(|previous| previous.upgrade())
                .filter(|previous| previous.entity_id() != cx.entity_id());
            if let Some(previous) = previous {
                previous.update(cx, |previous, cx| previous.pause(cx));
            }
        }
        self.handle(Event::Play, cx);
    }

    /// Plays or pauses to match `playing`, and does nothing once it does or
    /// after a failure.
    pub fn follow(&mut self, playing: bool, cx: &mut Context<Self>) {
        let running = match self.state() {
            PlayerState::Failed(_) => return,
            PlayerState::Playing(_) | PlayerState::Loading(_) => true,
            PlayerState::Idle | PlayerState::Paused(_) | PlayerState::Ended => false,
        };
        match (playing, running) {
            (true, false) => self.play(cx),
            (false, true) => self.pause(cx),
            _ => {}
        }
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.handle(Event::Pause, cx);
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        match self.state() {
            PlayerState::Playing(_) | PlayerState::Loading(Some(_)) => self.pause(cx),
            _ => self.play(cx),
        }
    }

    /// Seeks to `fraction` of the clip.
    pub fn seek(&mut self, fraction: f32, cx: &mut Context<Self>) {
        self.player.seek(fraction);
        cx.notify();
    }

    /// Renders frames for a box of `shown` points at `scale` pixels each.
    pub fn resize(&mut self, shown: Size<Pixels>, scale: f32) {
        self.player.resize(frame_size(shown, scale));
    }

    /// Holds the clip still while its seek track is pressed, so it shows
    /// where the pointer rests, and plays on after if it was playing.
    pub fn hold_scrub(&mut self, held: bool, cx: &mut Context<Self>) {
        if held {
            self.resume_after_scrub = matches!(
                self.state(),
                PlayerState::Playing(_) | PlayerState::Loading(Some(_))
            );
            if self.resume_after_scrub {
                self.pause(cx);
            }
        } else if std::mem::take(&mut self.resume_after_scrub) {
            self.play(cx);
        }
    }

    pub fn toggle_muted(&mut self, cx: &mut Context<Self>) {
        self.set_sound(self.sound().toggled(), cx);
    }

    /// Sets the level, from 0 to 1, unmuting.
    pub fn set_level(&mut self, level: f32, cx: &mut Context<Self>) {
        self.set_sound(self.sound().at(level), cx);
    }

    /// Also becomes where the next clip starts.
    fn set_sound(&mut self, sound: Sound, cx: &mut Context<Self>) {
        self.player.set_sound(sound);
        cx.set_global(sound);
        cx.notify();
    }

    fn receive(&mut self, signal: Signal, cx: &mut Context<Self>) {
        match signal {
            Signal::Frame => {
                if let Some(frame) = self.player.take_frame() {
                    self.frame = Some(frame);
                    // Each frame moves the position, so the seek bar glides
                    // at the clip's own rate. A loop shows no seek bar.
                    if self.playback == Playback::Watch
                        && matches!(self.state(), PlayerState::Playing(_))
                    {
                        self.player.poll();
                    }
                    cx.notify();
                }
            }
            Signal::Settled => {
                self.player.settled();
                cx.notify();
            }
            Signal::Event(event) => self.handle(event, cx),
        }
    }

    fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
        self.player.handle(event);
        let playing =
            self.playback == Playback::Watch && matches!(self.state(), PlayerState::Playing(_));
        match (playing, &self.clock) {
            (true, None) => self.clock = Some(cx.spawn(Self::tick)),
            (false, Some(_)) => self.clock = None,
            _ => {}
        }
        cx.notify();
    }

    /// Paints the newest frame into `bounds`, uploading it first if it has
    /// not been yet.
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        if let Some(frame) = self.frame.take() {
            self.present(&frame, window, cx);
        }
        let painted = match &self.screen {
            Screen::Blank => Ok(()),
            Screen::Texture { texture, .. } => window.paint_dynamic_texture(bounds, *texture),
            Screen::Image(image) => {
                window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false)
            }
        };
        if let Err(error) = painted {
            eprintln!("media player: paint: {error:#}");
        }
    }

    fn present(&mut self, frame: &Frame, window: &mut Window, cx: &mut App) {
        let Some((pixels, stride)) = frame.rows() else {
            return;
        };
        let size = (frame.width(), frame.height());
        let bounds = Bounds::new(
            point(DevicePixels(0), DevicePixels(0)),
            gpui_kit::size(DevicePixels(size.0 as i32), DevicePixels(size.1 as i32)),
        );
        match &self.screen {
            // A refused update keeps the last frame up; the next one tries again.
            Screen::Texture {
                texture,
                size: current,
                ..
            } if *current == size => {
                window
                    .update_dynamic_texture(*texture, bounds, pixels, stride)
                    .ok();
                return;
            }
            Screen::Image(_) => {}
            Screen::Blank | Screen::Texture { .. } => {
                self.clear_screen(cx);
                if let Ok(texture) = window.create_dynamic_texture(bounds.size, pixels, stride) {
                    self.screen = Screen::Texture {
                        texture,
                        size,
                        window: window.window_handle(),
                    };
                    return;
                }
            }
        }
        if let Some(image) = frame.to_render_image() {
            self.clear_screen(cx);
            self.screen = Screen::Image(Arc::new(image));
        }
    }

    /// Releases what the last frame was painted from.
    fn clear_screen(&mut self, cx: &mut App) {
        match std::mem::take(&mut self.screen) {
            Screen::Blank => {}
            // A clip is released while a window draws, so the texture goes
            // once the window is free.
            Screen::Texture {
                texture, window, ..
            } => cx.defer(move |cx| {
                window
                    .update(cx, |_, window, _| window.remove_dynamic_texture(texture))
                    .ok();
            }),
            Screen::Image(image) => cx.drop_image(image, None),
        }
    }

    async fn tick(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(POLL).await;
            let polled = this.update(cx, |this, cx| {
                this.player.poll();
                cx.notify();
            });
            if polled.is_err() {
                break;
            }
        }
    }
}

/// Pixels for a box of `shown` points at `scale`, the longest side capped.
fn frame_size(shown: Size<Pixels>, scale: f32) -> (u32, u32) {
    let (width, height) = (shown.width.as_f32() * scale, shown.height.as_f32() * scale);
    let fit = (LONGEST / width.max(height)).min(1.);
    let pixels = |side: f32| (side * fit).round().max(2.) as u32;
    (pixels(width), pixels(height))
}

/// The clip's newest frame, filling its box.
pub fn frame(player: Entity<MediaPlayer>) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            player.update(cx, |player, cx| player.paint(bounds, window, cx));
        },
    )
}
