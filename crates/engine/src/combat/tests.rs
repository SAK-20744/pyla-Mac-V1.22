use super::*;
use crate::{
    frame::Frame,
    settings::{Entry, Settings},
    strategy::Mode,
};
use std::cell::Cell;

fn tick<'a>(frame: &'a Frame, settings: &'a Settings, entry: &'a Entry) -> Tick<'a> {
    Tick {
        frame,
        objects: &[],
        terrain: None,
        entry,
        settings,
        now: 1.,
        captured_at: 1.,
        mode: Mode::Auto,
    }
}

fn action() -> Decision {
    Decision {
        direction: Some([0., 1.]),
        ability: Some("attack"),
        aim: Some([1., 0.]),
        ..Default::default()
    }
}

fn expires_after(n: u32) -> impl Fn() -> bool {
    let calls = Cell::new(0);
    move || {
        calls.set(calls.get() + 1);
        calls.get() <= n
    }
}

#[test]
fn stale_input_resets_contacts_and_only_delivered_actions_consume_cooldown() -> Result<()> {
    let settings = Settings::default();
    let entry = Entry::default();
    let frame = Frame::bgr(24, 16, [0, 255, 0].repeat(24 * 16))?;
    let t = tick(&frame, &settings, &entry);
    for last_fresh in 0..=3 {
        let mut touch = SimulatedTouch::default();
        let mut control = Combat::new(&settings.controls);
        let result = control.apply(&mut touch, &action(), &t, expires_after(last_fresh))?;
        assert_eq!(result, "Input suspended");
        assert!(!control.active());
        assert_eq!(touch.actions.last(), Some(&json!({"cancel_controls":true})));
        let delivered = last_fresh == 3;
        assert_eq!(
            touch.actions.iter().any(|a| a.get("tap").is_some()),
            delivered
        );
        assert_eq!(control.cooldowns.contains_key("gadget"), delivered);
        let retry = control.apply(&mut touch, &action(), &t, || true)?;
        assert_eq!(retry, if delivered { "Moving" } else { "gadget" });
    }
    Ok(())
}

#[test]
fn stale_charge_cancels_the_contact_before_start_or_release() -> Result<()> {
    let settings = Settings::default();
    let entry = Entry {
        hold_seconds: 0.5,
        ..Default::default()
    };
    let frame = Frame::bgr(10, 10, vec![0; 300])?;
    for (started, sent) in [(false, 3), (true, 0), (true, 2), (true, 3)] {
        let mut t = tick(&frame, &settings, &entry);
        let mut touch = SimulatedTouch::default();
        let mut control = Combat::new(&settings.controls);
        if started {
            assert_eq!(
                control.apply(&mut touch, &action(), &t, || true)?,
                "Charging attack"
            );
            assert!(control.active());
            t.now += 0.6;
        }
        let result = control.apply(&mut touch, &action(), &t, expires_after(sent))?;
        assert_eq!(result, "Input suspended");
        assert!(!control.active());
        assert_eq!(touch.actions.last(), Some(&json!({"cancel_controls":true})));
        let delivered = started && sent == 3;
        assert_eq!(
            touch.actions.iter().any(|a| a["release_attack"] == true),
            delivered
        );
        if delivered {
            assert_eq!(control.apply(&mut touch, &action(), &t, || true)?, "Moving");
        }
    }
    Ok(())
}

#[test]
fn a_charge_tracks_the_latest_target_and_expires_without_a_heartbeat() -> Result<()> {
    let settings = Settings::default();
    let entry = Entry {
        hold_seconds: 1.0,
        ..Default::default()
    };
    let frame = Frame::bgr(10, 10, vec![0; 300])?;
    let mut t = tick(&frame, &settings, &entry);
    let mut touch = SimulatedTouch::default();
    let mut control = Combat::new(&settings.controls);
    let mut d = action();
    assert_eq!(
        control.apply(&mut touch, &d, &t, || true)?,
        "Charging attack"
    );
    t.now += 0.9;
    assert_eq!(
        control.apply(&mut touch, &d, &t, || true)?,
        "Charge cancelled"
    );
    assert!(!control.active());
    for elapsed in [2., 2.6, 3.1] {
        t.now = elapsed;
        d.aim = Some([elapsed - 2., 0.25]);
        let result = control.apply(&mut touch, &d, &t, || true)?;
        assert_eq!(
            result,
            if elapsed < 3. {
                "Charging attack"
            } else {
                "attack"
            }
        );
    }
    let len = touch.actions.len();
    assert_eq!(touch.actions[len - 2]["aim"], json!(d.aim));
    assert_eq!(touch.actions[len - 1], json!({"release_attack":true}));
    Ok(())
}

#[test]
fn a_pass_never_charges_and_boxes_do_not_spend_abilities() -> Result<()> {
    let settings = Settings::default();
    let frame = Frame::bgr(24, 16, [0, 255, 0].repeat(24 * 16))?;
    for target in ["box", "enemy_spawnable", "ball", "goal"] {
        let passing = matches!(target, "ball" | "goal");
        let entry = Entry {
            hold_seconds: if passing { 1. } else { 0. },
            ..Default::default()
        };
        let mut t = tick(&frame, &settings, &entry);
        if passing {
            t.mode = Mode::Ball;
        }
        let d = Decision {
            holding_ball: passing,
            target_label: Some(target),
            ability: Some(match target {
                "ball" => "pass",
                "goal" => "shoot",
                _ => "attack",
            }),
            ..action()
        };
        let mut control = Combat::new(&settings.controls);
        let mut touch = SimulatedTouch::default();
        assert_eq!(
            control.apply(&mut touch, &d, &t, || true)?,
            d.ability.unwrap()
        );
        assert_eq!(
            touch.actions[1],
            json!({"tap":settings.controls["attack"],"aim":d.aim})
        );
        assert!(control.cooldowns.is_empty());
    }
    Ok(())
}

#[test]
fn custom_actions_follow_profile_permissions_and_independent_cooldowns() -> Result<()> {
    let settings = Settings::default();
    let frame = Frame::bgr(10, 10, vec![0; 300])?;
    let entry = Entry {
        abilities: vec!["super".into()],
        ..Default::default()
    };
    let mut t = tick(&frame, &settings, &entry);
    let mut d = Decision {
        script_actions: Some(vec!["gadget".into(), "attack".into(), "super".into()]),
        ..action()
    };
    let mut control = Combat::new(&settings.controls);
    let mut touch = SimulatedTouch::default();
    for (time, result) in [
        (1., "super"),
        (1.1, "Moving"),
        (1.4, "attack"),
        (1.9, "super"),
    ] {
        t.now = time;
        assert_eq!(control.apply(&mut touch, &d, &t, || true)?, result);
    }
    d.target_label = Some("enemy_spawnable");
    t.now = 3.;
    assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "attack");
    assert!(
        touch
            .actions
            .iter()
            .all(|a| a["tap"] != json!(settings.controls["gadget"]))
    );
    Ok(())
}

#[test]
fn explicit_style_aims_reach_individual_touches() -> Result<()> {
    let settings = Settings::default();
    let frame = Frame::bgr(10, 10, vec![0; 300])?;
    let entry = Entry::default();
    let t = tick(&frame, &settings, &entry);
    let d = Decision {
        script_actions: Some(vec!["attack".into(), "super".into()]),
        script_aims: vec![Some([1., 0.]), Some([0., -1.])],
        ..action()
    };
    let mut touch = SimulatedTouch::default();
    Combat::new(&settings.controls).apply(&mut touch, &d, &t, || true)?;
    assert_eq!(touch.actions[1]["aim"], json!([1., 0.]));
    assert_eq!(touch.actions[2]["tap"], json!(settings.controls["super"]));
    assert_eq!(touch.actions[2]["aim"], json!([0., -1.]));
    Ok(())
}

#[test]
fn thunder_frogs_throw_at_the_selected_range_over_cover() -> Result<()> {
    use crate::vision::{Detection, Terrain};
    let settings = Settings::parse("[[queue]]\nbrawler='Thunder Frogs'\nreach=0.5")?;
    let entry = &settings.queue[0];
    let frame = Frame::bgr(640, 360, vec![0; 640 * 360 * 3])?;
    let mut mask = vec![0; 256 * 144];
    for row in mask.chunks_mut(256) {
        row[137..140].fill(1);
    }
    let terrain = Terrain {
        w: 256,
        h: 144,
        data: mask.into(),
    };
    let [x, y] = settings.controls["attack"];
    let mut control = Combat::new(&settings.controls);
    let mut strategy = crate::strategy::Strategy::default();
    for (at, dx, dy) in [(1., 0.48, 0.), (2., 0.15, -0.2), (3., 0.3, 0.4)] {
        let objects = [
            ("player", [0.5, 0.5]),
            ("enemy", [0.5 + dx / frame.ratio(), 0.5 + dy]),
        ]
        .map(|(label, point)| Detection {
            label,
            point,
            score: 1.,
            bounds: [0.; 4],
        });
        let mut t = tick(&frame, &settings, entry);
        t.terrain = Some(&terrain);
        t.objects = &objects;
        t.captured_at = at;
        t.now = at;
        let decision = strategy.decide(&t)?;
        let mut touch = SimulatedTouch::default();
        assert_eq!(control.apply(&mut touch, &decision, &t, || true)?, "attack");
        let action = touch.actions.last().unwrap();
        assert_eq!(action["swipe"][0], json!([x, y]));
        assert_eq!(action["ms"], 72);
        let [a, b]: Point = serde_json::from_value(action["swipe"][1].clone())?;
        assert!(((a - x) * frame.ratio() / 0.09 - dx / entry.reach).abs() < 1e-6);
        assert!(((b - y) / 0.09 - dy / entry.reach).abs() < 1e-6);
    }
    Ok(())
}

#[test]
fn thunder_frogs_script_keeps_distance_and_skips_unaimed_attacks() -> Result<()> {
    let settings = Settings::parse("[[queue]]\nbrawler='Thunder Frogs'\nreach=0.5")?;
    let frame = Frame::bgr(24, 16, vec![0; 24 * 16 * 3])?;
    let t = tick(&frame, &settings, &settings.queue[0]);
    let mut touch = SimulatedTouch::default();
    let mut control = Combat::new(&settings.controls);
    let mut d = Decision {
        script_actions: Some(vec!["attack".into()]),
        ..Default::default()
    };
    assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "Waiting");
    assert!(touch.actions.is_empty());
    d.script_aims = vec![Some([0., -270.])];
    assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "attack");
    let [x, y] = settings.controls["attack"];
    assert_eq!(touch.actions[0]["swipe"][1], json!([x, y - 0.045]));
    Ok(())
}

#[test]
fn scripted_super_drags_only_with_a_target_for_spike_dynamike_and_griff() -> Result<()> {
    use crate::vision::{Detection, Terrain};
    let settings = Settings::default();
    let frame = Frame::bgr(10, 10, vec![0; 300])?;
    let mask = Terrain {
        w: 10,
        h: 10,
        data: std::sync::Arc::new(vec![0; 100]),
    };
    let objects = ["player", "enemy"].map(|label| Detection {
        label,
        point: [if label == "player" { 0.5 } else { 0.75 }, 0.5],
        score: 1.,
        bounds: [0.; 4],
    });
    for (name, scale) in [("Spike", 0.5), ("Dynamike", 0.5), ("Griff", 1.)] {
        let entry = Entry {
            brawler: name.into(),
            super_reach: 0.5,
            abilities: vec!["super".into()],
            ..Default::default()
        };
        let mut t = tick(&frame, &settings, &entry);
        let d = Decision {
            script_actions: Some(vec!["super".into()]),
            ..Default::default()
        };
        let mut control = Combat::new(&settings.controls);
        let mut touch = SimulatedTouch::default();
        control.apply(&mut touch, &d, &t, || true)?;
        assert!(touch.actions.is_empty());
        t.terrain = Some(&mask);
        t.objects = &objects;
        assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "super");
        let [x, y] = settings.controls["super"];
        if name == "Griff" {
            assert_eq!(touch.actions[0]["aim"], json!([1., 0.]));
        } else {
            assert_eq!(touch.actions[0]["swipe"][1], json!([x + 0.09 * scale, y]));
        }
    }
    Ok(())
}

#[test]
fn every_catalog_brawler_has_a_super_policy() {
    for name in crate::settings::CATALOG.keys() {
        assert_ne!(
            supers::Kind::from_name(name),
            supers::Kind::Legacy,
            "{name}"
        );
    }
}

#[test]
fn multi_stage_supers_recheck_charge_target_and_time() -> Result<()> {
    use crate::vision::{Detection, Terrain};
    let settings = Settings::default();
    let frame = Frame::bgr(40, 40, [0, 255, 255].repeat(1600))?;
    let dark = Frame::bgr(40, 40, vec![0; 4800])?;
    let mask = Terrain {
        w: 40,
        h: 40,
        data: std::sync::Arc::new(vec![0; 1600]),
    };
    let mut objects = ["player", "enemy"].map(|label| Detection {
        label,
        point: [if label == "player" { 0.5 } else { 0.88 }, 0.5],
        score: 1.,
        bounds: [0.; 4],
    });
    for name in ["Rey", "Melodie", "Thunder Frogs"] {
        let entry = Entry {
            brawler: name.into(),
            abilities: vec!["super".into()],
            super_reach: 0.4,
            ..Default::default()
        };
        let mut control = Combat::new(&settings.controls);
        let mut touch = SimulatedTouch::default();
        for (time, visible, charged) in [
            (1., true, true),
            (1.1, true, true),
            (1.9, false, true),
            (2., true, false),
            (2.6, true, true),
            (3.6, true, true),
        ] {
            let mut t = tick(if charged { &frame } else { &dark }, &settings, &entry);
            t.terrain = Some(&mask);
            t.now = time;
            t.captured_at = time;
            objects[1].point[0] = if time > 2. { 0.12 } else { 0.88 };
            t.objects = if visible { &objects } else { &objects[..1] };
            control.apply(&mut touch, &Decision::default(), &t, || true)?;
            if time <= 2. {
                assert_eq!(touch.actions.len(), 1, "{name} {time}");
            }
        }
        if name == "Rey" {
            assert_eq!(touch.actions.len(), 2);
            assert!(touch.actions.iter().all(|a| a.get("tap").is_some()));
        } else if name == "Melodie" {
            assert_eq!(touch.actions.len(), 3);
            assert_eq!(touch.actions[0]["aim"], json!([1., 0.]));
            assert_eq!(touch.actions[1]["aim"], json!([-1., 0.]));
        } else {
            assert_eq!(touch.actions.len(), 3);
            let x = settings.controls["super"][0];
            assert!(touch.actions[0]["swipe"][1][0].as_f64().unwrap() > x);
            assert!(touch.actions[1]["swipe"][1][0].as_f64().unwrap() < x);
        }
        assert!(!control.active());
    }
    Ok(())
}

#[test]
fn scripted_placement_keeps_distance_and_directional_casts_keep_full_throw() -> Result<()> {
    let settings = Settings::default();
    let frame = Frame::bgr(10, 10, vec![0; 300])?;
    let mut policy = supers::Supers::default();
    for (name, scale) in [("Spike", 0.25), ("Barley", 0.25), ("Griff", 1.)] {
        let entry = Entry {
            brawler: name.into(),
            super_reach: 0.5,
            ..Default::default()
        };
        policy.select(name);
        let t = tick(&frame, &settings, &entry);
        assert_eq!(
            policy.scripted(&t, Some([0., 1.]), Some(135.)),
            Some([0., scale])
        );
    }
    Ok(())
}

#[test]
fn native_and_scripted_supers_distinguish_cover_types() -> Result<()> {
    use crate::vision::{Detection, Terrain};
    let frame = Frame::bgr(40, 40, vec![0; 4800])?;
    let objects = ["player", "enemy"].map(|label| Detection {
        label,
        point: [if label == "player" { 0.4 } else { 0.6 }, 0.5],
        score: 1.,
        bounds: [0.; 4],
    });
    for (name, ordinary, solid) in [
        ("Spike", true, true),
        ("Dynamike", true, true),
        ("Mandy", true, true),
        ("Frank", true, false),
        ("Griff", false, false),
    ] {
        let settings = Settings::parse(&format!("[[queue]]\nbrawler='{name}'"))?;
        let mut policy = supers::Supers::default();
        policy.select(name);
        for (id, clear) in [(1, ordinary), (6, solid), (4, true)] {
            let mut cells = vec![0; 1600];
            cells[820] = id;
            let mask = Terrain {
                w: 40,
                h: 40,
                data: std::sync::Arc::new(cells),
            };
            let mut t = tick(&frame, &settings, &settings.queue[0]);
            t.terrain = Some(&mask);
            t.objects = &objects;
            assert_eq!(policy.aim(&t).is_some(), clear, "native {name} {id}");
            assert_eq!(
                policy.scripted(&t, Some([1., 0.]), Some(216.)).is_some(),
                clear,
                "script {name} {id}"
            );
        }
    }
    Ok(())
}

#[test]
fn support_cooldown_does_not_block_an_enemy_shot() -> Result<()> {
    let settings = Settings {
        minimum_attack_delay: 0.1,
        ..Settings::default()
    };
    let frame = Frame::bgr(40, 40, vec![0; 4800])?;
    let mut t = tick(&frame, &settings, &settings.queue[0]);
    let mut control = Combat::new(&settings.controls);
    let mut touch = SimulatedTouch::default();
    let mut d = action();
    d.target_label = Some("teammate");
    for (now, expected) in [(1., 1), (1.25, 1), (1.5, 2)] {
        t.now = now;
        t.captured_at = now;
        control.apply(&mut touch, &d, &t, || true)?;
        assert_eq!(
            touch
                .actions
                .iter()
                .filter(|a| a.get("tap").is_some())
                .count(),
            expected
        );
    }
    d.target_label = Some("enemy");
    t.now = 1.7;
    t.captured_at = 1.7;
    assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "attack");
    Ok(())
}

#[test]
fn aimed_gadgets_use_distance_and_skip_obstructed_casts() -> Result<()> {
    use crate::vision::{Detection, Terrain};
    let frame = Frame::bgr(160, 100, [0, 255, 0].repeat(16000))?;
    let objects = ["player", "enemy"].map(|label| Detection {
        label,
        point: [if label == "player" { 0.4 } else { 0.525 }, 0.5],
        score: 1.,
        bounds: [0.; 4],
    });
    let mask = Terrain {
        w: 160,
        h: 100,
        data: vec![0; 16000].into(),
    };
    let wall = Terrain {
        data: vec![1; 16000].into(),
        ..mask.clone()
    };
    for (name, mode, expected) in [("Gale", "direction", 0.25), ("Spike", "place", 0.2)] {
        let settings = Settings::parse(&format!(
            "[[queue]]\nbrawler='{name}'\ngadget_mode='{mode}'\ngadget_range=0.25"
        ))?;
        let mut t = tick(&frame, &settings, &settings.queue[0]);
        t.objects = &objects;
        t.terrain = Some(&wall);
        let d = Decision {
            target_label: Some("enemy"),
            attack_offset: Some([0.2, 0.]),
            direction: None,
            ..action()
        };
        let mut control = Combat::new(&settings.controls);
        let mut touch = SimulatedTouch::default();
        assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "attack");
        assert!(!control.cooldowns.contains_key("gadget"));
        t.terrain = Some(&mask);
        t.now += 0.5;
        t.captured_at = t.now;
        assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "gadget");
        let event = touch.actions.last().unwrap();
        assert_eq!(event["swipe"][0], json!(settings.controls["gadget"]));
        let dx = event["swipe"][1][0].as_f64().unwrap() - settings.controls["gadget"][0];
        assert!((dx * frame.ratio() / 0.09 - expected / 0.25).abs() < 1e-6);
        assert_eq!(event["ms"], 72);
    }
    Ok(())
}

#[test]
fn gadget_scripts_preserve_placement_and_respect_tap_mode() -> Result<()> {
    use crate::vision::{Detection, Terrain};
    let frame = Frame::bgr(100, 100, vec![0; 30000])?;
    let objects = [Detection {
        label: "player",
        point: [0.5, 0.5],
        score: 1.,
        bounds: [0.; 4],
    }];
    let mask = Terrain {
        w: 100,
        h: 100,
        data: vec![0; 10000].into(),
    };
    let settings = Settings::default();
    for (mode, scale) in [
        (GadgetMode::Place, 0.5),
        (GadgetMode::Direction, 1.),
        (GadgetMode::Tap, 0.),
    ] {
        let entry = Entry {
            gadget_mode: mode,
            gadget_range: 0.2,
            ..Default::default()
        };
        let mut t = tick(&frame, &settings, &entry);
        t.objects = &objects;
        t.terrain = Some(&mask);
        let mut d = Decision {
            script_actions: Some(vec!["gadget".into()]),
            ..Default::default()
        };
        let mut touch = SimulatedTouch::default();
        let mut control = Combat::new(&settings.controls);
        if mode != GadgetMode::Tap {
            assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "Waiting");
            assert!(touch.actions.is_empty());
        }
        d.script_aims = vec![Some([0., -108.])];
        assert_eq!(control.apply(&mut touch, &d, &t, || true)?, "gadget");
        let start = settings.controls["gadget"];
        if mode == GadgetMode::Tap {
            assert_eq!(touch.actions[0], json!({"tap":start,"aim":null}));
        } else {
            let y = touch.actions[0]["swipe"][1][1].as_f64().unwrap();
            assert!((start[1] - y - scale * 0.09).abs() < 1e-6);
        }
    }
    assert!(Settings::parse("[[queue]]\ngadget_range=0.0").is_err());
    assert!(Settings::parse("[[queue]]\ngadget_mode='bad'").is_err());
    Ok(())
}

#[test]
fn attack_interval_does_not_restart_when_a_gadget_fires() -> Result<()> {
    let settings = Settings {
        minimum_attack_delay: 2.,
        ..Default::default()
    };
    let ready = Frame::bgr(40, 40, [0, 255, 0].repeat(1600))?;
    let dark = Frame::bgr(40, 40, vec![0; 4800])?;
    let mut touch = SimulatedTouch::default();
    let mut combat = Combat::new(&settings.controls);
    for (time, frame, expected) in [
        (1., &dark, "attack"),
        (1.4, &ready, "gadget"),
        (2.9, &dark, "Moving"),
        (3.1, &dark, "attack"),
    ] {
        let t = Tick {
            now: time,
            captured_at: time,
            ..tick(frame, &settings, &settings.queue[0])
        };
        assert_eq!(combat.apply(&mut touch, &action(), &t, || true)?, expected);
    }
    Ok(())
}

#[test]
fn scripts_cannot_spend_abilities_or_drop_the_ball_while_carrying() -> Result<()> {
    let settings = Settings::default();
    let frame = Frame::bgr(40, 40, vec![0; 4800])?;
    let t = tick(&frame, &settings, &settings.queue[0]);
    let mut touch = SimulatedTouch::default();
    let d = Decision {
        holding_ball: true,
        script_actions: Some(
            ["super", "gadget", "hypercharge", "attack"]
                .map(String::from)
                .into(),
        ),
        ..action()
    };
    Combat::new(&settings.controls).apply(&mut touch, &d, &t, || true)?;
    assert_eq!(touch.actions.len(), 1);
    assert!(touch.actions[0].get("move").is_some());
    Ok(())
}
