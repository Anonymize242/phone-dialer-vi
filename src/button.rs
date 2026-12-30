//! The Dial Pad button beside the phone while its Contacts app is open. The movie (`button.gfx`) is
//! the wardrobe screen of VIper's appearance menu, unchanged. It is loaded once and then only
//! hidden: unloading it can hang the game.

use viper::{Error, Game, Movie, MovieArg};

static MOVIE: &[u8] = include_bytes!("button.gfx");

#[derive(Default)]
pub struct Button {
    movie: Option<Movie>,
    failed: bool,
    /// Shown, for a controller or not.
    shown: Option<bool>,
}

impl Button {
    /// Shows it. The movie needs a moment the first time: call it again until then.
    pub fn show(&mut self, g: &Game<'_>, by_pad: bool) {
        if self.shown == Some(by_pad) {
            return;
        }
        if self.failed {
            // The words alone, then.
            let _ = g.help_text(if by_pad { "RB: Dial Pad" } else { "E: Dial Pad" }, 60_000);
            self.shown = Some(by_pad);
            return;
        }
        match self.draw(g, by_pad) {
            Ok(()) => {
                if self.shown.replace(by_pad).is_none() {
                    viper::log!("Dial Pad button shown");
                }
            }
            Err(Error::NotReady) => {}
            Err(e) => {
                viper::log!("the Dial Pad button can't be shown: {e}");
                self.failed = true;
            }
        }
    }

    fn draw(&mut self, g: &Game<'_>, by_pad: bool) -> viper::Result<()> {
        if self.movie.is_none() {
            self.movie = Some(g.load_movie(MOVIE)?);
        }
        let Some(m) = self.movie.as_mut().filter(|m| m.ready(g)) else { return Err(Error::NotReady) };
        // SAFETY: only called from timers, which run on the home thread in the hook.
        let (w, _) = unsafe { viper_rt::ui::ui_size() }.unwrap_or((1920.0, 1080.0));
        let text = MovieArg::Str;
        let (row, hint) = if by_pad {
            ("Dial Pad\tRB or Y", "Press RB or Y to open the dial pad")
        } else {
            ("Dial Pad\tE", "Press E to open the dial pad")
        };
        let args = [
            MovieArg::Num(f64::from(w) / 1920.0),
            text(""),
            text("CONTACTS"),
            text(""),
            text(""),
            text(row),
            MovieArg::Int(0),
            text(""),
            text(hint),
            text(""),
        ];
        m.call(g, "root.wr_set", &args)?;
        m.show(g)
    }

    pub fn hide(&mut self, g: &Game<'_>) {
        if self.shown.take().is_none() {
            return;
        }
        if self.failed {
            let _ = g.clear_help_text();
        }
        if let Some(m) = self.movie.as_mut() {
            let _ = m.call(g, "root.wr_hide", &[]);
            m.hide(g);
        }
    }
}
