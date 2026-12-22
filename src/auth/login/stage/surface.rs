use std::ops::Range;

use gpui_kit::*;

#[derive(Default)]
pub(super) struct Surface {
    pub pixels: Vec<u8>,
    pub standing: Vec<bool>,
    drawn: Range<usize>,
    texture: Option<Canvas>,
}

#[derive(Clone, Copy)]
struct Canvas {
    texture: DynamicTexture,
    size: (usize, usize),
    owner: AnyWindowHandle,
}

impl Global for Surface {}

pub fn release_stage(window: &mut Window, cx: &mut App) {
    if cx.has_global::<Surface>()
        && let Some(canvas) = cx.remove_global::<Surface>().texture
        && canvas.owner == window.window_handle()
    {
        window.remove_dynamic_texture(canvas.texture);
    }
}

impl Surface {
    pub fn texture(&mut self, size: (usize, usize), window: &mut Window) -> Option<DynamicTexture> {
        let owner = window.window_handle();
        if let Some(canvas) = self.texture
            && canvas.size == size
            && canvas.owner == owner
        {
            return Some(canvas.texture);
        }
        if let Some(old) = self.texture.take()
            && old.owner == owner
        {
            window.remove_dynamic_texture(old.texture);
        }
        let (width, height) = size;
        let texture = window
            .create_dynamic_texture(
                gpui_kit::size(DevicePixels(width as i32), DevicePixels(height as i32)),
                &vec![0; width * height * 4],
                (width * 4) as u32,
            )
            .ok()?;
        self.texture = Some(Canvas {
            texture,
            size,
            owner,
        });
        self.drawn = 0..0;
        Some(texture)
    }

    pub fn rows_to_redraw(&mut self, rows: Range<usize>) -> Range<usize> {
        let before = std::mem::replace(&mut self.drawn, rows.clone());
        if before.is_empty() {
            return rows;
        }
        before.start.min(rows.start)..before.end.max(rows.end)
    }
}
