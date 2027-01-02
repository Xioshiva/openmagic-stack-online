//! What clients send. Everything in here comes from strangers.

use crate::*;

/// A request with the number that its answer carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Numbered {
    pub id: Option<Id>,
    pub request: Request,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello {
        protocol: u32,
        #[serde(default)]
        client: String,
        #[serde(default)]
        gzip: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    Create {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        figure: Option<String>,
        #[serde(default)]
        options: Options,
    },
    Join {
        room: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        figure: Option<String>,
    },
    Resume {
        room: String,
        token: String,
        #[serde(default)]
        seen: usize,
        /// The game that `seen` is about. In another one, nothing was seen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<u32>,
    },

    /// For a program that hears everybody and only tells who speaks.
    Attach {
        room: String,
        key: String,
    },

    Deck {
        list: String,
        #[serde(default)]
        name: String,
    },
    Ready {
        ready: bool,
    },
    Options {
        options: Changes,
    },
    Bot {
        seat: usize,
        bot: String,
        list: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        figure: Option<String>,
        /// What the deck is called, for the players to read.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        deck: String,
    },
    Figure {
        figure: Option<String>,
    },
    Name {
        name: String,
    },
    Free {
        seat: usize,
    },
    Start {},

    Choose {
        revision: usize,
        option: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<u32>,
    },
    TakeBack {
        revision: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<u32>,
    },
    /// What would be tapped for this option, or without one for what is being cast. Changes nothing.
    Payment {
        revision: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        option: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<u32>,
    },
    /// How the fight would end, as it stands or with these attackers or blocks. Changes nothing.
    ForeseeFight {
        revision: usize,
        #[serde(default)]
        plan: Vec<rules_session::Fight>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<u32>,
    },
    /// Gives up this game.
    Concede {},
    /// Gives up this game and all others of the match.
    ConcedeMatch {},
    /// Between two games of a match: I play the next one with this deck, or without
    /// the lists with the one I have.
    Sideboard {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        main: Option<Vec<(String, u32)>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sideboard: Option<Vec<(String, u32)>>,
    },
    /// After a game: turns up the next card of my library, or of this bot's.
    NextCard {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<usize>,
    },
    /// After a game: shows my hand to everybody, or this bot's.
    ShowHand {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<usize>,
    },
    Look {
        #[serde(default)]
        seen: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<u32>,
    },
    Prefs(Prefs),
    StandIn {
        seat: usize,
        bot: Option<String>,
    },

    Say {
        text: String,
    },
    /// Shows a feeling, such as "nice".
    Emote {
        emote: String,
    },
    Voice {
        level: f32,
        /// Whose voice. Only for a program that came with `attach`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<usize>,
    },
    VoiceKey {},
    Signal {
        to: usize,
        data: Value,
    },
    Record {},
    Cards {
        cards: Vec<u32>,
    },
    Ping {},
    Leave {},
}

impl Request {
    /// What it counts against the limit of requests.
    pub fn cost(&self) -> u32 {
        match self {
            Request::Deck { .. } | Request::Bot { .. } | Request::Sideboard { .. } => 10,
            Request::Cards { .. } | Request::Record {} | Request::Signal { .. } | Request::Look { .. } => 5,
            // Everybody gets the whole game again.
            Request::NextCard { .. } | Request::ShowHand { .. } => 5,
            // The engine tries it on a copy of the game.
            Request::Payment { .. } | Request::ForeseeFight { .. } => 2,
            _ => 1,
        }
    }
}

impl Numbered {
    /// Reads a message. The `id` is given back even if the rest is wrong, as
    /// far as it can be found.
    pub fn read(text: &str) -> Result<Numbered, Failure> {
        let bad = |message: String| Failure::new(ErrorCode::BadRequest, message);
        let mut body: Map<String, Value> = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
        let id = match body.remove("id") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_u64().ok_or_else(|| bad("id has to be a whole number".into()))?),
        };
        let request = serde_json::from_value(Value::Object(body)).map_err(|e| bad(e.to_string()).with_id(id))?;
        Ok(Numbered { id, request })
    }

    pub fn to_json(&self) -> String {
        let mut v = serde_json::to_value(&self.request).expect("requests are plain data");
        if let Some(id) = self.id {
            v["id"] = id.into();
        }
        v.to_string()
    }
}

/// How a room is set up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub format: String,
    pub seats: usize,
    /// 1 for single games. With 3, two players play until one of them has won two, with
    /// sideboarding in between.
    pub best_of: u32,
    pub pace_ms: u64,
    pub clock: Option<Clock>,
    pub locked: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: "commander".into(),
            seats: 4,
            best_of: 1,
            pace_ms: 400,
            clock: None,
            locked: false,
        }
    }
}

impl Options {
    /// What is wrong with them, apart from the format.
    pub fn problem(&self) -> Option<String> {
        if !(2..=MAX_SEATS).contains(&self.seats) {
            return Some(format!("a room has 2 to {MAX_SEATS} seats"));
        }
        if !LENGTHS.contains(&self.best_of) {
            return Some("best_of is 1 or 3".into());
        }
        if self.pace_ms > 3000 {
            return Some("pace_ms is 0 to 3000".into());
        }
        let clock = self.clock.as_ref()?;
        if !(5..=3600).contains(&clock.free_s) || clock.reserve_s > 36_000 {
            return Some("free_s is 5 to 3600 and reserve_s is 0 to 36000".into());
        }
        None
    }
}

/// What the host wants to be different in the [`Options`]. What is left out stays.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Changes {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seats: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub best_of: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pace_ms: Option<u64>,
    /// `Some(None)`, which is `null` in a message, takes the clock away.
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub clock: Option<Option<Clock>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
}

/// Something that is there, even if it is `null`.
fn given<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Changes {
    /// These options with the changes made.
    pub fn onto(self, old: &Options) -> Options {
        let old = old.clone();
        // Matches are for two. Whoever asks for more seats gives them up.
        let more = self.seats.is_some_and(|n| n > 2);
        Options {
            format: self.format.unwrap_or(old.format),
            seats: self.seats.unwrap_or(old.seats),
            best_of: self.best_of.unwrap_or(if more { 1 } else { old.best_of }),
            pace_ms: self.pace_ms.unwrap_or(old.pace_ms),
            clock: self.clock.unwrap_or(old.clock),
            locked: self.locked.unwrap_or(old.locked),
        }
    }
}

impl From<Options> for Changes {
    fn from(o: Options) -> Self {
        Changes {
            format: Some(o.format),
            seats: Some(o.seats),
            best_of: Some(o.best_of),
            pace_ms: Some(o.pace_ms),
            clock: Some(o.clock),
            locked: Some(o.locked),
        }
    }
}

/// A time limit, in seconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    /// Each time the game comes to a player.
    pub free_s: u64,
    /// For the whole game, used after that. In a match, each game has its own.
    #[serde(default)]
    pub reserve_s: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    impl Request {
        fn to_json_for_tests(&self) -> String {
            let (id, request) = (None, self.clone());
            Numbered { id, request }.to_json()
        }
    }

    fn read(v: Value) -> Result<Numbered, Failure> {
        Numbered::read(&v.to_string())
    }

    #[test]
    fn requests_are_read_strictly() {
        let ok = read(json!({"type": "choose", "id": 7, "revision": 3, "option": 1})).unwrap();
        assert_eq!(ok.id, Some(7));
        assert_eq!(Numbered::read(&ok.to_json()).unwrap(), ok);
        assert!(read(json!({"type": "leave"})).is_ok());
        assert!(read(json!({"type": "concede"})).is_ok());
        let keep = read(json!({"type": "sideboard"})).unwrap();
        assert_eq!(Numbered::read(&keep.to_json()).unwrap(), keep);
        let lists = json!({"type": "sideboard", "main": [["Forest", 60]], "sideboard": []});
        let changed = read(lists).unwrap();
        assert_eq!(Numbered::read(&changed.to_json()).unwrap(), changed);

        let wrong = read(json!({"type": "choose", "id": 8, "revision": -1, "option": 1})).unwrap_err();
        assert_eq!((wrong.id, wrong.code), (Some(8), ErrorCode::BadRequest));
        let fight =
            json!({"type": "foresee_fight", "revision": 3, "plan": [{"creature": 31, "against": {"player": 1}}]});
        for v in [
            fight,
            json!({"type": "payment", "id": 9, "revision": 3, "option": 1, "game": 2}),
        ] {
            let ok = read(v).unwrap();
            assert_eq!(Numbered::read(&ok.to_json()).unwrap(), ok);
        }
        for v in [
            json!({"type": "foresee_fight", "revision": 3, "plan": [{"creature": 31}]}),
            json!({"type": "jump"}),
            json!({"type": "leave", "why": 1}),
            json!({"type": "ping", "id": "one"}),
            json!({"type": "create", "name": "x", "options": {"chairs": 3}}),
            json!({"type": "prefs", "stops": "never"}),
            json!({"type": "sideboard", "main": [["Forest", -1]], "sideboard": []}),
            json!({"type": "sideboard", "main": {"Forest": 60}}),
            json!([1, 2]),
            json!(null),
        ] {
            assert!(read(v.clone()).is_err(), "{v}");
        }
        assert!(Numbered::read(&"[".repeat(60_000)).is_err());
    }

    #[test]
    fn options_change_in_parts() {
        let old = Options {
            format: "open".into(),
            clock: Some(Clock {
                free_s: 30,
                reserve_s: 0,
            }),
            ..Options::default()
        };
        let change = |v: Value| match read(json!({"type": "options", "options": v})).unwrap().request {
            Request::Options { options } => {
                let again = Numbered::read(
                    &Request::Options {
                        options: options.clone(),
                    }
                    .to_json_for_tests(),
                );
                assert_eq!(
                    again.unwrap().request,
                    Request::Options {
                        options: options.clone()
                    }
                );
                options.onto(&old)
            }
            _ => panic!(),
        };
        assert_eq!(change(json!({})), old);
        let faster = change(json!({"pace_ms": 0}));
        assert_eq!(
            (faster.pace_ms, &*faster.format, &faster.clock),
            (0, "open", &old.clock)
        );
        assert_eq!(change(json!({"clock": null})).clock, None);
        assert_eq!(change(json!({"best_of": 3})).best_of, 3);
        assert_eq!(change(json!({"clock": {"free_s": 9}})).clock.unwrap().free_s, 9);
        assert_eq!(Changes::from(old.clone()).onto(&Options::default()), old);
    }

    #[test]
    fn matches_are_best_of_three_and_for_two() {
        let of = |best_of, seats| Options {
            best_of,
            seats,
            ..Options::default()
        };
        for good in LENGTHS {
            assert_eq!(of(good, 2).problem(), None);
        }
        for bad in [0, 2, 5, u32::MAX] {
            assert!(of(bad, 2).problem().is_some(), "{bad}");
        }
        let change = |v: Value| serde_json::from_value::<Changes>(v).unwrap().onto(&of(3, 2)).best_of;
        assert_eq!(change(json!({"seats": 4})), 1);
        assert_eq!(change(json!({"seats": 2, "pace_ms": 0})), 3);
    }

    #[test]
    fn prefs_have_defaults() {
        let all = read(json!({"type": "prefs"})).unwrap();
        assert_eq!(all.request, Request::Prefs(Prefs::default()));
        let v = json!({"type": "prefs", "stops": "useful", "auto_pay": "always", "stop_at": {"mine": ["upkeep"]},
            "skip": {"turn": 3, "step": "end"}, "triggers": [{"card": "Soul Warden", "yes": true}]});
        let Request::Prefs(p) = read(v).unwrap().request else {
            panic!()
        };
        assert_eq!(p.auto_pay, AutoPay::Word(Always::Always));
        assert_eq!(p.stop_at.mine, [rules_core::Step::Upkeep]);
        assert!(!p.skip.unwrap().whatever_happens);
        assert!(p.triggers[0].yes && !p.order_triggers);
    }
}
