//! What the interaction test asks for, and the recording it makes.
//!
//! It is about how people press by themselves: how the pressure rises and falls,
//! how fast, and when. So nothing here may tell them how to press, or that they
//! did it wrong.

use crate::driver::Report;
use crate::lang::tr;
use serde_json::{json, Value as Json};

/// Names of things to use. The recording has them in English, whatever is shown.
pub const FILES: [&str; 6] = ["Notes", "Budget", "Photo", "Letter", "Recipe", "Plan"];
pub const DAYS: [&str; 5] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    Click,
    Force,
    /// A click that is held first, and pressed harder then.
    Deepen,
    Double,
    DoubleForce,
    /// Into the folder.
    Drag,
    /// A force click that is dragged from its start.
    ForceDrag,
    /// A drag that is pressed harder on its way.
    DragDeepen,
    /// To the mark.
    Slide,
    /// The whole sentence.
    Select,
}

/// One thing to do in the test.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ask {
    pub what: Do,
    /// The widget's name.
    pub on: &'static str,
    pub fingers: u8,
}

const fn ask(what: Do, on: &'static str, fingers: u8) -> Ask {
    Ask { what, on, fingers }
}

/// The same for everyone, so that recordings can be compared. Mixed, so that
/// nobody gets used to one of them. Most are force clicks: how those begin is
/// what we know the least about.
const ASKS: [Ask; 55] = [
    ask(Do::Click, "Budget", 1),
    ask(Do::Force, "Photo", 1),
    ask(Do::Click, "Tuesday", 1),
    ask(Do::Force, "Friday", 1),
    ask(Do::Click, "OK", 1),
    ask(Do::Deepen, "Budget", 1),
    ask(Do::Click, "Notes", 2),
    ask(Do::Force, "Recipe", 1),
    ask(Do::Double, "Folder", 1),
    ask(Do::Force, "OK", 1),
    ask(Do::Drag, "Letter", 1),
    ask(Do::Force, "Plan", 2),
    ask(Do::Click, "Plan", 3),
    ask(Do::ForceDrag, "Budget", 1),
    ask(Do::Force, "Monday", 1),
    ask(Do::Deepen, "Wednesday", 1),
    ask(Do::Slide, "Slider", 1),
    ask(Do::Force, "Letter", 1),
    ask(Do::DoubleForce, "Notes", 1),
    ask(Do::Click, "Switch", 1),
    ask(Do::Force, "Notes", 3),
    ask(Do::Click, "Letter", 1),
    ask(Do::Force, "Tuesday", 1),
    ask(Do::Deepen, "Recipe", 2),
    ask(Do::Select, "Sentence", 1),
    ask(Do::Force, "Budget", 1),
    ask(Do::DragDeepen, "Recipe", 1),
    ask(Do::Click, "Wednesday", 2),
    ask(Do::Force, "Folder", 1),
    ask(Do::Click, "Friday", 1),
    ask(Do::Deepen, "Photo", 1),
    ask(Do::Double, "Photo", 1),
    ask(Do::Force, "Photo", 2),
    ask(Do::Click, "Recipe", 3),
    ask(Do::DoubleForce, "Tuesday", 1),
    ask(Do::Force, "Plan", 1),
    ask(Do::Drag, "Notes", 1),
    ask(Do::Deepen, "Monday", 1),
    ask(Do::Force, "Budget", 3),
    ask(Do::ForceDrag, "Photo", 1),
    ask(Do::Click, "Switch", 1),
    ask(Do::Force, "Thursday", 1),
    ask(Do::Force, "Recipe", 1),
    ask(Do::Slide, "Slider", 1),
    ask(Do::Click, "Photo", 2),
    ask(Do::DragDeepen, "Plan", 1),
    ask(Do::Deepen, "Letter", 3),
    ask(Do::Force, "Friday", 2),
    ask(Do::Click, "Folder", 1),
    ask(Do::Force, "Notes", 1),
    ask(Do::DoubleForce, "Folder", 1),
    ask(Do::Deepen, "Plan", 1),
    ask(Do::Click, "Thursday", 1),
    ask(Do::ForceDrag, "Letter", 1),
    ask(Do::Force, "OK", 1),
];

/// What this trackpad can be asked for.
pub fn asks(max_fingers: u8, has_force: bool) -> Vec<Ask> {
    let can = |a: &&Ask| a.fingers <= max_fingers && (has_force || !a.is_force());
    ASKS.iter().filter(can).copied().collect()
}

impl Ask {
    pub fn text(&self) -> String {
        // Each is a whole sentence: words go in another order elsewhere.
        let on = match self.on {
            "Folder" => tr!("the folder"),
            "OK" => tr!("the OK button"),
            "Switch" => tr!("the switch"),
            name => tr(name),
        };
        let fingers = match self.fingers {
            2 => Some(tr!("two fingers")),
            3 => Some(tr!("three fingers")),
            _ => None,
        };
        match (self.what, fingers) {
            (Do::Click, None) => tr!("Click {thing}", thing = on),
            (Do::Click, Some(n)) => {
                tr!("Click {thing} with {fingers}", thing = on, fingers = n)
            }
            (Do::Force, None) => tr!("Force click {thing}", thing = on),
            (Do::Force, Some(n)) => {
                tr!(
                    "Force click {thing} with {fingers}",
                    thing = on,
                    fingers = n
                )
            }
            (Do::Deepen, None) => {
                tr!(
                    "Click {thing}, and force click before you let go",
                    thing = on
                )
            }
            (Do::Deepen, Some(n)) => tr!(
                "Click {thing} with {fingers}, and force click before you let go",
                thing = on,
                fingers = n
            ),
            (Do::Double, _) => tr!("Double-click {thing}", thing = on),
            (Do::DoubleForce, _) => tr!("Double force click {thing}", thing = on),
            (Do::Drag, _) => tr!("Drag {file} into the folder", file = on),
            (Do::ForceDrag, _) => {
                tr!("Force click {file} and drag it into the folder", file = on)
            }
            (Do::DragDeepen, _) => {
                tr!(
                    "Drag {file} into the folder, and force click on the way",
                    file = on
                )
            }
            (Do::Slide, _) => tr!("Move the slider to the mark").into(),
            (Do::Select, _) => tr!("Select the whole sentence").into(),
        }
    }

    /// Whether a force click is part of it.
    pub fn is_force(&self) -> bool {
        matches!(
            self.what,
            Do::Force | Do::Deepen | Do::DoubleForce | Do::ForceDrag | Do::DragDeepen
        )
    }

    fn name(&self) -> &'static str {
        match self.what {
            Do::Click => "click",
            Do::Force => "force",
            Do::Deepen => "click, then force",
            Do::Double => "double click",
            Do::DoubleForce => "double force",
            Do::Drag => "drag",
            Do::ForceDrag => "force, then drag",
            Do::DragDeepen => "drag, then force",
            Do::Slide => "slide",
            Do::Select => "select",
        }
    }
}

/// One press as the driver saw it, from its first click level to its end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Press {
    /// How often it got to the force click. Two force clicks can be one press,
    /// when the finger does not let go enough in between.
    pub forces: u32,
    /// It began with the force click, without the click before it.
    pub is_straight: bool,
    /// On the trackpad when it began.
    pub fingers: u8,
}

/// The recording, in the order things came in. Times are microseconds since
/// its start.
pub struct Record {
    start: u64,
    about: Json,
    events: Vec<Json>,
    press: Option<Press>,
    /// Whether the last report was at the force click.
    is_deep: bool,
    pub done: u32,
}

impl Record {
    /// `start` is of `CLOCK_MONOTONIC`, as all times given to it. `about`
    /// tells the trackpad, its settings and the versions.
    pub fn new(start: u64, about: Json) -> Self {
        Record {
            start,
            about,
            events: vec![],
            press: None,
            is_deep: false,
            done: 0,
        }
    }

    /// Starts the clock.
    pub fn begin(&mut self, at: u64) {
        self.start = at;
    }

    pub fn add(&mut self, at: u64, mut event: Json) {
        event["t"] = at.saturating_sub(self.start).into();
        self.events.push(event);
    }

    pub fn ask(&mut self, at: u64, ask: &Ask) {
        self.add(
            at,
            json!({ "ask": ask.name(), "on": ask.on, "fingers": ask.fingers }),
        );
    }

    /// How the last ask ended.
    pub fn done(&mut self, at: u64, press: Press) {
        self.done += 1;
        let got = if press.forces > 0 { "force" } else { "click" };
        let mut event = json!({ "got": got, "fingers": press.fingers });
        if press.is_straight {
            event["straight"] = true.into();
        }
        self.add(at, event);
    }

    /// Takes what the trackpad reported. Returns the last press that ended.
    pub fn reports(&mut self, reports: &[Report]) -> Option<Press> {
        let mut ended = None;
        let start = self.start;
        for report in reports.iter().filter(|r| r.at >= start) {
            let touches: Vec<_> = report.touches.iter().map(|t| (t.id, t.pressure)).collect();
            let mut event = json!({ "touches": touches });
            let spots: Vec<_> = report.touches.iter().filter_map(|t| t.spot).collect();
            if !spots.is_empty() {
                event["spots"] = json!(spots);
            }
            if let Some(level) = &report.pressed {
                event["pressed"] = level.as_str().into();
            }
            self.add(report.at, event);
            let level = report.pressed.as_deref();
            let was_deep = std::mem::replace(&mut self.is_deep, level == Some("force"));
            match level {
                Some("click" | "force") => {
                    let press = self.press.get_or_insert(Press {
                        forces: 0,
                        is_straight: level == Some("force"),
                        fingers: report.touches.len() as u8,
                    });
                    press.forces += u32::from(self.is_deep && !was_deep);
                }
                _ => ended = self.press.take().or(ended),
            }
        }
        ended
    }

    pub fn is_pressed(&self) -> bool {
        self.press.is_some()
    }

    /// The file: JSON with one event in each line.
    pub fn text(&self) -> String {
        let events: Vec<_> = self.events.iter().map(Json::to_string).collect();
        format!(
            "{{\"format\": 1,\n\"about\": {},\n\"events\": [\n{}\n]}}\n",
            self.about,
            events.join(",\n")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::Touch;

    fn report(at: u64, pressures: &[f64], pressed: Option<&str>) -> Report {
        let touch = |(id, p): (usize, &f64)| Touch {
            id: id as u8,
            pressure: Some(*p),
            spot: Some([5, 9, 7, -1]),
        };
        Report {
            at,
            touches: pressures.iter().enumerate().map(touch).collect(),
            pressed: pressed.map(Into::into),
        }
    }

    #[test]
    fn a_press_is_a_force_click_once_it_got_that_far() {
        let mut record = Record::new(100, json!({}));
        let click = Some("click");
        assert_eq!(record.reports(&[report(90, &[50.], click)]), None);
        assert!(record.press.is_none(), "from before the start");
        assert_eq!(
            record.reports(&[
                report(110, &[35., 9.], click),
                report(120, &[170.], Some("force"))
            ]),
            None
        );
        // Easing off goes back to the click first.
        let end = [report(130, &[90.], click), report(140, &[8.], None)];
        let press = Press {
            forces: 1,
            is_straight: false,
            fingers: 2,
        };
        assert_eq!(record.reports(&end), Some(press));
        assert_eq!(record.reports(&[report(150, &[], None)]), None);
        record.done(160, press);
        assert_eq!(
            record.events.last(),
            Some(&json!({ "t": 60, "got": "force", "fingers": 2 }))
        );
    }

    #[test]
    fn a_force_click_can_come_without_a_click() {
        let mut record = Record::new(0, json!({}));
        // Kept back until it is clear.
        let begin = [(1, 40., None), (2, 90., Some("force"))].map(|(t, p, l)| report(t, &[p], l));
        assert_eq!(record.reports(&begin), None);
        let press = record.reports(&[report(3, &[60.], None)]).unwrap();
        assert!(press.is_straight);
        record.done(4, press);
        assert_eq!(record.events.last().unwrap()["straight"], true);
    }

    #[test]
    fn two_force_clicks_can_be_one_press() {
        let mut record = Record::new(0, json!({}));
        let levels = ["click", "force", "force", "click", "force", "click"];
        for (at, level) in levels.into_iter().enumerate() {
            assert_eq!(
                record.reports(&[report(at as u64, &[60.], Some(level))]),
                None
            );
            assert!(record.is_pressed());
        }
        let press = record.reports(&[report(9, &[5.], None)]).unwrap();
        assert_eq!(press.forces, 2);
        assert!(!record.is_pressed());
    }

    #[test]
    fn the_file_is_json_with_times_from_the_start() {
        let mut record = Record::new(1000, json!({ "driver": "0.1.13" }));
        record.ask(1000, &ASKS[0]);
        record.reports(&[report(1010, &[35.5], Some("click"))]);
        let file: Json = serde_json::from_str(&record.text()).unwrap();
        assert_eq!(file["about"]["driver"], "0.1.13");
        assert_eq!(
            file["events"],
            json!([
                { "t": 0, "ask": "click", "on": "Budget", "fingers": 1 },
                { "t": 10, "touches": [[0, 35.5]], "spots": [[5, 9, 7, -1]], "pressed": "click" },
            ])
        );
    }

    #[test]
    fn nobody_is_asked_for_what_the_trackpad_cannot_do() {
        assert_eq!(asks(5, true).len(), ASKS.len());
        let few = asks(2, false);
        assert!(!few.is_empty());
        assert!(few.iter().all(|a| a.fingers <= 2 && !a.is_force()));
    }
}
