//! The conversation can be scrolled to its real end, whatever is in it. Runs
//! the window without a screen, on the renderer the app uses.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, Rgb8Pixel, VecModel};
use wireferry_ui::{AppWindow, ChatItem, Store};

/// The room below the last bubble.
const GAP: usize = 16;

struct Screenless {
    window: Rc<MinimalSoftwareWindow>,
    now: Rc<Cell<u64>>,
}

impl Platform for Screenless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(self.now.get())
    }
}

struct Chat {
    window: Rc<MinimalSoftwareWindow>,
    now: Rc<Cell<u64>>,
    ui: AppWindow,
    items: Rc<VecModel<ChatItem>>,
}

impl Chat {
    fn run(&self) {
        // Drawing creates the new entries; the scrolling follows from them.
        for _ in 0..2 {
            for _ in 0..15 {
                self.now.set(self.now.get() + 16);
                slint::platform::update_timers_and_animations();
            }
            self.pixels();
        }
    }

    fn pixels(&self) -> (usize, Vec<Rgb8Pixel>) {
        let size = self.window.window().size();
        let width = size.width as usize;
        let mut pixels = vec![Rgb8Pixel::default(); width * size.height as usize];
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, width);
        });
        (width, pixels)
    }

    fn add(&self, item: ChatItem) {
        self.items.push(ChatItem {
            kind: 2,
            id: self.items.row_count().to_string().into(),
            time: "12:00".into(),
            ..item
        });
        self.run();
    }

    fn text(&self, text: &str) {
        self.add(ChatItem {
            text: text.into(),
            ..Default::default()
        });
    }

    fn to_end(&self) {
        let store = self.ui.global::<Store>();
        store.set_scroll_end(store.get_scroll_end() + 1);
        self.run();
    }

    fn wheel(&self, delta_y: f32) {
        self.window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: LogicalPosition::new(600., 200.),
                delta_x: 0.,
                delta_y,
            });
        self.run();
    }

    /// The empty rows between the last bubble and the message box, looking down
    /// a column that goes through every received bubble.
    fn gap(&self) -> usize {
        let (width, pixels) = self.pixels();
        let column = |offset: usize| pixels.iter().skip(offset).step_by(width).copied();
        // Left of the bubbles there is only the background.
        let background: Vec<_> = column(270).collect();
        let bubbles: Vec<_> = column(330).collect();
        let chat = background[background.len() / 2];
        let bottom = background.iter().rposition(|pixel| *pixel == chat).unwrap();
        let last = (0..=bottom)
            .rev()
            .find(|row| bubbles[*row] != chat)
            .unwrap();
        bottom - last
    }

    #[track_caller]
    fn assert_at_end(&self) {
        // The bubble's shadow is 1 px lower.
        let gap = self.gap();
        assert!((GAP - 2..=GAP).contains(&gap), "{gap} px below the end");
    }
}

// One test: Slint takes one platform per process, on one thread.
#[test]
fn the_conversation_scrolls_to_its_end() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let now = Rc::new(Cell::new(1));
    slint::platform::set_platform(Box::new(Screenless {
        window: window.clone(),
        now: now.clone(),
    }))
    .unwrap();
    let ui = AppWindow::new().unwrap();
    let items = Rc::new(VecModel::default());
    let store = ui.global::<Store>();
    store.set_has_chat(true);
    store.set_items(items.clone().into());
    ui.show().unwrap();
    window.set_size(PhysicalSize::new(1100, 720));
    let chat = Chat {
        window,
        now,
        ui,
        items,
    };

    for number in 0..30 {
        chat.text(&format!("a short message, number {number}"));
    }
    chat.assert_at_end();

    // Long messages: with line breaks, and wrapped by the bubble.
    let lines = "a line of its own\n".repeat(60);
    let wrapped = "words that have to wrap in the bubble ".repeat(60);
    chat.text(&lines);
    chat.assert_at_end();
    chat.text(&wrapped);
    chat.assert_at_end();
    chat.add(ChatItem {
        has_links: true,
        rich: slint::StyledText::from_plain_text(&wrapped),
        ..Default::default()
    });
    chat.assert_at_end();
    chat.add(ChatItem {
        failed: true,
        text: wrapped.as_str().into(),
        ..Default::default()
    });
    chat.assert_at_end();
    chat.text("after them");
    chat.assert_at_end();

    // Another width wraps them differently.
    for width in [720, 1600, 1100] {
        chat.window.set_size(PhysicalSize::new(width, 720));
        chat.run();
        chat.assert_at_end();
    }

    // A long draft makes the message box higher, sending it lower again.
    let store = chat.ui.global::<Store>();
    store.set_draft(wrapped.as_str().into());
    chat.run();
    chat.assert_at_end();
    store.set_draft("".into());
    chat.run();
    chat.assert_at_end();

    // Scrolled up, it stays put; back at the end, it follows again.
    chat.wheel(120.);
    let (_, before) = chat.pixels();
    chat.text(&wrapped);
    let (width, after) = chat.pixels();
    // Without the scroll bar, which gets shorter.
    let same = before
        .iter()
        .zip(&after)
        .enumerate()
        .all(|(index, (old, new))| index % width > width - 20 || index / width > 600 || old == new);
    assert!(same, "a new message moved the conversation");
    for _ in 0..12 {
        chat.wheel(-120.);
    }
    chat.assert_at_end();
    chat.text("and one more");
    chat.assert_at_end();

    // Fewer entries, and another conversation.
    chat.items.remove(chat.items.row_count() - 2);
    chat.run();
    chat.assert_at_end();
    chat.wheel(600.);
    chat.to_end();
    chat.assert_at_end();
}
