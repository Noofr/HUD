//! The widget/dashboard view state machine. Pure: no I/O, no clock; callers pass monotonic ms.

/// Safety cap: a transition that never reports `done` settles after this long.
pub const CAP_MS: u64 = 1200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View { Widget, Opening, Dashboard, Folding }

impl View {
    pub fn settled(self) -> bool { matches!(self, View::Widget | View::Dashboard) }
    pub fn as_str(self) -> &'static str {
        match self {
            View::Widget => "widget",
            View::Opening => "opening",
            View::Dashboard => "dashboard",
            View::Folding => "folding",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target { Widget, Dashboard }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind { Widget, Full }

/// What the window layer / shell must do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Region(RegionKind),
    Page(View),
    Save(Target),
    Topmost(bool),
}

#[derive(Debug)]
pub struct ViewMachine {
    state: View,
    pending: Option<Target>,
    started: u64,
    on_top: bool,
}

impl ViewMachine {
    /// Emits nothing: the caller applies the initial region and then calls `set_on_top`.
    pub fn new(start: Target) -> ViewMachine {
        let state = match start { Target::Widget => View::Widget, Target::Dashboard => View::Dashboard };
        ViewMachine { state, pending: None, started: 0, on_top: false }
    }

    pub fn state(&self) -> View { self.state }

    /// The pin the machine was last told about (`set_on_top`).
    pub fn on_top(&self) -> bool { self.on_top }

    pub fn request(&mut self, to: Target, now_ms: u64) -> Vec<Effect> {
        match self.state {
            View::Widget if to == Target::Dashboard => self.begin(to, now_ms),
            View::Dashboard if to == Target::Widget => self.begin(to, now_ms),
            View::Opening | View::Folding => { self.pending = Some(to); Vec::new() }
            _ => Vec::new(),
        }
    }

    pub fn done(&mut self, now_ms: u64) -> Vec<Effect> {
        let (landed, mut fx) = match self.state {
            View::Opening => (Target::Dashboard, vec![Effect::Page(View::Dashboard), Effect::Save(Target::Dashboard), Effect::Topmost(false)]),
            View::Folding => (Target::Widget, vec![
                Effect::Region(RegionKind::Widget), Effect::Page(View::Widget),
                Effect::Save(Target::Widget), Effect::Topmost(self.on_top),
            ]),
            _ => return Vec::new(),
        };
        self.state = match landed { Target::Widget => View::Widget, Target::Dashboard => View::Dashboard };
        if let Some(p) = self.pending.take() {
            fx.extend(self.request(p, now_ms));
        }
        fx
    }

    pub fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        if !self.state.settled() && now_ms.saturating_sub(self.started) >= CAP_MS {
            self.done(now_ms)
        } else {
            Vec::new()
        }
    }

    pub fn set_on_top(&mut self, on_top: bool) -> Vec<Effect> {
        self.on_top = on_top;
        if self.state == View::Widget { vec![Effect::Topmost(on_top)] } else { Vec::new() }
    }

    fn begin(&mut self, to: Target, now_ms: u64) -> Vec<Effect> {
        self.started = now_ms;
        self.pending = None;
        match to {
            Target::Dashboard => {
                self.state = View::Opening;
                vec![Effect::Topmost(false), Effect::Region(RegionKind::Full), Effect::Page(View::Opening)]
            }
            Target::Widget => {
                self.state = View::Folding;
                vec![Effect::Page(View::Folding)]
            }
        }
    }
}
