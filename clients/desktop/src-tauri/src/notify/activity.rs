//! Tray-sized version of the app's mint terminal prompt. Keep the chevron
//! still and replace the cursor with a typing wave during a turn.
use std::time::Duration;

use tauri::image::Image;
use tauri::tray::TrayIcon;
use tokio::sync::watch;

const FRAME_TIME: Duration = Duration::from_millis(110);
const LIFT: [usize; 10] = [0, 2, 4, 5, 4, 2, 0, 0, 0, 0];

pub(super) fn icon(frame: Option<usize>) -> Image<'static> {
    // Draw at twice the bar's 18px size for smooth diagonals on scale-down.
    const SIDE: usize = 36;
    let mut rgba = vec![0; SIDE * SIDE * 4];
    let mut paint = |x: usize, y: usize, color: [u8; 4]| {
        let offset = 4 * (y * SIDE + x);
        rgba[offset..offset + 4].copy_from_slice(&color);
    };
    for y in 5usize..31 {
        let x = 14 - y.abs_diff(17usize).min(y.abs_diff(18usize));
        for col in x..x + 6 {
            paint(col, y, [121, 220, 178, 255]);
        }
    }
    const WHITE: [u8; 4] = [239, 245, 250, 255];
    if let Some(frame) = frame {
        for dot in 0..3 {
            let lift = LIFT[(frame + LIFT.len() - 2 * dot) % LIFT.len()];
            for y in 0..5 {
                for x in 0..5 {
                    if (x == 0 || x == 4) && (y == 0 || y == 4) {
                        continue;
                    }
                    paint(17 + 7 * dot + x, 26 - lift + y, WHITE);
                }
            }
        }
    } else {
        for y in 26..31 {
            for x in 18..34 {
                paint(x, y, WHITE);
            }
        }
    }
    Image::new_owned(rgba, SIDE as u32, SIDE as u32)
}

pub(super) struct Animation(watch::Sender<bool>);

impl Animation {
    pub(super) fn start(tray: TrayIcon) -> Self {
        let (tx, rx) = watch::channel(false);
        tauri::async_runtime::spawn(animate(rx, move |frame| {
            let _ = tray.set_icon(Some(icon(frame)));
        }));
        Self(tx)
    }

    pub(super) fn set_running(&self, running: bool) {
        self.0.send_if_modified(|current| {
            let changed = *current != running;
            *current = running;
            changed
        });
    }
}

// One worker for the tray. No timer while idle, and stopping a turn
// interrupts the current frame immediately.
async fn animate(mut running: watch::Receiver<bool>, mut draw: impl FnMut(Option<usize>)) {
    let mut frame = 0;
    while running.changed().await.is_ok() {
        while *running.borrow_and_update() {
            draw(Some(frame));
            frame = (frame + 1) % LIFT.len();
            tokio::select! {
                result = running.changed() => if result.is_err() { return; },
                () = tokio::time::sleep(FRAME_TIME) => {}
            }
        }
        draw(None);
        frame = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn animates_only_during_work() {
        let (tx, rx) = watch::channel(false);
        let (frames, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(animate(rx, move |frame| frames.send(frame).unwrap()));
        let animation = Animation(tx);
        animation.set_running(true);
        for i in 0..=LIFT.len() {
            assert_eq!(seen.recv().await, Some(Some(i % LIFT.len())));
            animation.set_running(true);
        }
        animation.set_running(false);
        assert_eq!(seen.recv().await, Some(None));
        tokio::time::advance(Duration::from_secs(5)).await;
        assert!(seen.try_recv().is_err());
        drop(animation);
        task.await.unwrap();
    }
}
