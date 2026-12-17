use alyp_engine::{
    frame::Frame,
    settings::Settings,
    strategy::{Mode, Strategy, Tick, super_target},
    vision::{Detection, Terrain},
};
use serde_json::{Value, json};
use std::io::{Cursor, Read};
use std::sync::Arc;
use zip::ZipArchive;

fn compare(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-8
        }
        (Value::Object(o), Value::Object(p)) => {
            o.len() == p.len() && o.iter().all(|(k, v)| compare(v, &p[k]))
        }
        (Value::Array(o), Value::Array(p)) => {
            o.len() == p.len() && o.iter().zip(p).all(|(a, b)| compare(a, b))
        }
        _ => a == b,
    }
}

#[test]
fn reference_strategy() -> anyhow::Result<()> {
    let mut reference = ZipArchive::new(Cursor::new(include_bytes!("fixtures/decisions.zip")))?;
    let mut lines = String::new();
    reference
        .by_name("strategy.jsonl")?
        .read_to_string(&mut lines)?;
    assert_eq!(lines.lines().count(), 1600);
    let mut current = usize::MAX;
    let mut engine = Strategy::default();
    let mut smooth = Strategy::default();
    let mut angled = 0;
    let mut source = None;
    let mut mismatch = 0;
    for (i, line) in lines.lines().enumerate() {
        let (s, w, h, entry, mode, priorities, now, objects, expected, expected_super): (
            usize,
            usize,
            usize,
            _,
            String,
            _,
            f64,
            Vec<Value>,
            Value,
            Value,
        ) = serde_json::from_str(line)?;
        if s != current {
            let mut data = vec![0; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    if s % 3 == 0 && x < w / 2 || s % 7 == 0 && y < h / 2 {
                        data[(y * w + x) * 3..(y * w + x) * 3 + 3]
                            .copy_from_slice(&[135, 230, 193]);
                    } else if s % 10 == 0 {
                        data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[255, 164, 50]);
                    }
                }
            }
            let mut field = Vec::with_capacity(w * h);
            reference
                .by_name(&format!("map{s}.bin"))?
                .read_to_end(&mut field)?;
            assert_eq!(field.len(), w * h);
            source = Some((
                Frame::bgr(w, h, data)?,
                Terrain {
                    w,
                    h,
                    data: Arc::new(field),
                },
            ));
            current = s;
            engine = Strategy::default();
            smooth = Strategy::default();
        }
        let (frame, mask) = source.as_ref().unwrap();
        let objects: Vec<_> = objects
            .iter()
            .map(|o| Detection {
                label: [
                    "player",
                    "teammate",
                    "ball",
                    "enemy",
                    "enemy_spawnable",
                    "teammate_indicator",
                    "power_cube",
                    "box",
                ]
                .iter()
                .find(|&&s| s == o["label"])
                .unwrap(),
                score: o["score"].as_f64().unwrap() as f32,
                point: serde_json::from_value(o["point"].clone()).unwrap(),
                bounds: serde_json::from_value(o["box"].clone()).unwrap(),
            })
            .collect();
        let settings = Settings {
            smooth_movement: false,
            // These recordings predate dodge and its camera-compensated aim.
            projectile_dodge: false,
            custom_priorities: priorities,
            ..Default::default()
        };
        let tick = Tick {
            frame,
            objects: &objects,
            terrain: Some(mask),
            entry: &entry,
            settings: &settings,
            now,
            captured_at: now - 0.01,
            mode: if mode.ends_with("showdown") {
                Mode::Showdown
            } else {
                Mode::resolve(&mode, false, &objects)
            },
        };
        let output = engine.decide(&tick)?;
        let continuous = smooth.decide(&Tick {
            mode: Mode::resolve(&mode, false, &objects),
            settings: &Settings {
                smooth_movement: true,
                projectile_dodge: Settings::default().projectile_dodge,
                ..settings.clone()
            },
            ..tick
        })?;
        smooth.movement(continuous.direction, now);
        if let Some([dx, dy]) = continuous.direction {
            assert!(
                (dx.hypot(dy) - 1.).abs() < 1e-8,
                "invalid joystick at frame {i}"
            );
            if dx.abs().min(dy.abs()) > 1e-5 && (dx.abs() - dy.abs()).abs() > 1e-5 {
                angled += 1;
            }
        }
        let aim = super_target(
            &objects,
            mask,
            frame.ratio(),
            &entry,
            mode.ends_with("showdown"),
        );
        engine.movement(output.direction, now);
        if !compare(&json!(output), &expected) || !compare(&json!(aim), &expected_super) {
            mismatch += 1;
            if mismatch < 10 {
                eprintln!(
                    "#{i}: {} vs {}. dir {:?} vs {}; aim {:?} vs {}; path {} vs {}",
                    output.reason,
                    expected["reason"],
                    output.direction,
                    expected["direction"],
                    output.aim,
                    expected["aim"],
                    output.path.len(),
                    expected["path"].as_array().unwrap().len()
                );
            }
        }
    }
    assert_eq!(mismatch, 0);
    assert!(angled > 0);
    Ok(())
}

#[test]
fn spike_duo_profile_regroups_and_leads_crossing_targets() -> anyhow::Result<()> {
    let duo = Settings::parse(include_str!("../../../profiles/spike-duo-1000.toml"))?;
    let mut balanced = duo.clone();
    balanced.queue[0].style = "balanced".into();
    balanced.queue[0].retreat_range = 0.2787;
    balanced.queue[0].projectile_speed = 0.;
    let frame = Frame::bgr(640, 360, vec![0; 640 * 360 * 3])?;
    let map = Terrain {
        w: 256,
        h: 144,
        data: Arc::new(vec![0; 256 * 144]),
    };
    let actor = |label, point| Detection {
        label,
        point,
        score: 1.,
        bounds: [0.; 4],
    };
    let decide = |s: &Settings, strategy: &mut Strategy, x: f64, y: f64, now: f64, ally: bool| {
        let objects = [
            actor("player", [0.5, 0.5]),
            actor("enemy", [x, y]),
            actor("teammate", [0.25, 0.5]),
        ];
        strategy.decide(&Tick {
            frame: &frame,
            objects: &objects[..if ally { 3 } else { 2 }],
            terrain: Some(&map),
            entry: &s.queue[0],
            settings: s,
            now,
            captured_at: now,
            mode: Mode::TeamShowdown,
        })
    };
    let mut stock = Strategy::default();
    let mut trial = Strategy::default();
    assert_eq!(
        decide(&balanced, &mut stock, 0.85, 0.5, 1., true)?.reason,
        "Closing distance"
    );
    assert_eq!(
        decide(&duo, &mut trial, 0.85, 0.5, 1., true)?.reason,
        "Moving toward an ally"
    );
    assert_eq!(
        decide(&balanced, &mut stock, 0.68, 0.5, 2., false)?.reason,
        "Moving and firing"
    );
    assert_eq!(
        decide(&duo, &mut trial, 0.68, 0.5, 2., false)?.reason,
        "Backing away"
    );
    for (s, engine) in [(&balanced, &mut stock), (&duo, &mut trial)] {
        decide(s, engine, 0.7, 0.5, 3., false)?;
    }
    let direct = decide(&balanced, &mut stock, 0.7, 0.51, 3.1, false)?
        .aim
        .unwrap();
    let lead = decide(&duo, &mut trial, 0.7, 0.51, 3.1, false)?
        .aim
        .unwrap();
    assert!(lead[1] > direct[1] && lead[0] > 0.);
    Ok(())
}

struct Duo {
    settings: Settings,
    strategy: Strategy,
    frame: Frame,
    terrain: Terrain,
}

impl Duo {
    fn new() -> anyhow::Result<Self> {
        Ok(Self {
            settings: Settings::parse(include_str!("../../../profiles/spike-duo-1000.toml"))?,
            strategy: Strategy::default(),
            frame: Frame::bgr(640, 360, vec![0; 640 * 360 * 3])?,
            terrain: Terrain {
                w: 256,
                h: 144,
                data: Arc::new(vec![0; 256 * 144]),
            },
        })
    }

    fn tick(
        &mut self,
        now: f64,
        actors: &[(&'static str, f64)],
    ) -> anyhow::Result<alyp_engine::strategy::Decision> {
        self.tick_at(now, actors, 0.5)
    }

    fn tick_at(
        &mut self,
        now: f64,
        actors: &[(&'static str, f64)],
        y: f64,
    ) -> anyhow::Result<alyp_engine::strategy::Decision> {
        let objects = std::iter::once(("player", 0.5))
            .chain(actors.iter().copied())
            .map(|(label, x)| Detection {
                label,
                point: [x, if label == "player" { 0.5 } else { y }],
                score: 0.95,
                bounds: [0.; 4],
            })
            .collect::<Vec<_>>();
        let decision = self.strategy.decide(&Tick {
            frame: &self.frame,
            objects: &objects,
            terrain: Some(&self.terrain),
            entry: &self.settings.queue[0],
            settings: &self.settings,
            now,
            captured_at: now,
            mode: Mode::TeamShowdown,
        })?;
        self.strategy.movement(decision.direction, now);
        Ok(decision)
    }
}

#[test]
fn support_closes_on_an_uncontested_box_before_following_an_ally() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    game.settings.spline_paths = true;
    let far = game.tick(1., &[("teammate", 0.2), ("box", 0.8)])?;
    assert_eq!(far.reason, "Moving toward a box");
    assert!(far.direction.is_some_and(|d| d[0] > 0.));
    let near = game.tick(1.1, &[("teammate", 0.2), ("box", 0.62)])?;
    assert_eq!(near.target_label, Some("box"));
    assert_eq!(near.ability, Some("attack"));
    Ok(())
}

#[test]
fn guarding_player_moves_into_adjacent_cover() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    game.settings.spline_paths = true;
    for row in Arc::make_mut(&mut game.terrain.data).chunks_mut(256) {
        row[131..139].fill(2);
    }
    let d = game.tick(1., &[("teammate", 0.54)])?;
    assert_eq!(d.reason, "Moving into nearby cover");
    assert!(d.direction.is_some_and(|p| p[0] > 0.));
    Ok(())
}

#[test]
fn spline_follow_bridges_a_missed_ally_and_holds_nearby() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    game.settings.spline_paths = true;
    assert_eq!(
        game.tick(1., &[("teammate", 0.70)])?.reason,
        "Moving toward an ally"
    );
    assert_eq!(game.tick(1.1, &[])?.reason, "Moving toward an ally");
    assert_eq!(game.tick(1.5, &[])?.reason, "Exploring");
    assert_eq!(
        game.tick(1.6, &[("teammate", 0.54)])?.reason,
        "Guarding position"
    );
    Ok(())
}

#[test]
fn support_fires_at_clear_target_when_lead_exceeds_reach() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    duo.tick(1., &[("enemy", 0.72)])?;
    let shot = duo.tick(1.1, &[("enemy", 0.74)])?;
    assert_eq!(shot.ability, Some("attack"));
    assert_eq!(shot.aim, Some([1., 0.]));
    assert_ne!(shot.reason, "Closing distance");
    for row in Arc::make_mut(&mut duo.terrain.data).chunks_mut(256) {
        row[155] = 1;
    }
    assert!(duo.tick(1.2, &[("enemy", 0.74)])?.aim.is_none());
    Ok(())
}

#[test]
fn support_does_not_chase_a_distant_enemy() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    let decision = duo.tick(1., &[("enemy", 0.86), ("teammate", 0.44)])?;
    assert_ne!(decision.reason, "Closing distance");
    assert!(decision.aim.is_none());
    Ok(())
}

#[test]
fn support_finishes_a_cube_pickup_through_a_brief_dropout() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    let mate = ("teammate", 0.25);
    let cube = ("power_cube", 0.60);
    assert_eq!(duo.tick(1., &[mate, cube])?.reason, "power_cube");
    let gap = duo.tick(1.1, &[mate])?;
    assert!(gap.direction.unwrap()[0] > 0.);
    assert_eq!(duo.tick(1.4, &[mate])?.reason, "Moving toward an ally");
    duo.tick(2., &[mate, cube])?;
    assert_eq!(
        duo.tick(2.1, &[mate, ("enemy", 0.58)])?.reason,
        "Backing away"
    );
    assert_eq!(duo.tick(2.15, &[mate])?.reason, "Moving toward an ally");
    Ok(())
}

#[test]
fn ally_follow_uses_continuous_screen_angles() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    for degree in 0..360 {
        let (dy, dx) = (degree as f64).to_radians().sin_cos();
        let mate = [("teammate", 0.5 + 0.35 * dx * 9. / 16.)];
        let result = duo.tick_at(1. + degree as f64, &mate, 0.5 + 0.35 * dy)?;
        let [x, y] = result.direction.unwrap();
        assert!(
            (x - dx).hypot(y - dy) < 1e-6,
            "{degree} degrees gave {x}, {y}"
        );
    }
    Ok(())
}

#[test]
fn support_anticipates_closing_distance_without_losing_fire() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    duo.tick(1., &[("enemy", 0.725)])?;
    let incoming = duo.tick(1.1, &[("enemy", 0.7025)])?;
    assert_eq!(incoming.reason, "Backing away");
    assert!(incoming.direction.unwrap()[0] < 0.);
    assert_eq!(incoming.ability, Some("attack"));
    let leaving = duo.tick(1.2, &[("enemy", 0.725)])?;
    assert_ne!(leaving.reason, "Backing away");
    duo.tick(1.25, &[])?;
    assert_ne!(duo.tick(1.3, &[("enemy", 0.7025)])?.reason, "Backing away");
    Ok(())
}

#[test]
fn health_retreat_needs_two_reads_and_releases_on_recovery() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    let bar = |fill: usize| {
        let mut pixels = vec![0; 640 * 360 * 3];
        for y in 120..124 {
            for x in 300..300 + fill {
                pixels[3 * (y * 640 + x) + 1] = 200;
            }
        }
        Frame::bgr(640, 360, pixels)
    };
    duo.frame = bar(10)?;
    assert_ne!(duo.tick(1., &[])?.reason, "Recovering health");
    assert_eq!(duo.tick(1.05, &[])?.reason, "Recovering health");
    assert_eq!(duo.tick(1.1, &[("enemy", 0.72)])?.reason, "Backing away");
    duo.frame = bar(36)?;
    assert_ne!(duo.tick(1.15, &[])?.reason, "Recovering health");
    Ok(())
}

#[test]
fn incoming_highlights_must_move_consistently_before_dodging() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    duo.settings.projectile_dodge = true;
    for (i, x) in [440, 440, 440, 420, 400, 380].into_iter().enumerate() {
        let mut pixels = vec![0; 640 * 360 * 3];
        for y in 179..183 {
            for col in x..x + 5 {
                pixels[3 * (640 * y + col) + 2] = 250;
            }
        }
        duo.frame = Frame::bgr(640, 360, pixels)?;
        let d = duo.tick(1. + i as f64 * 0.05, &[])?;
        if i < 5 {
            assert_ne!(d.reason, "Dodging incoming shot");
        } else {
            assert_eq!(d.reason, "Dodging incoming shot");
            assert!(d.direction.unwrap()[1].abs() > 0.99);
        }
    }
    Ok(())
}

#[test]
fn delay_changes_lead_but_not_untracked_aim() -> anyhow::Result<()> {
    let test = |delay: u32| -> anyhow::Result<_> {
        let mut duo = Duo::new()?;
        duo.settings.aim_delay_ms = delay;
        let a = duo.tick_at(1., &[("enemy", 0.70)], 0.50)?.aim.unwrap();
        let b = duo.tick_at(1.1, &[("enemy", 0.70)], 0.51)?.aim.unwrap();
        Ok((a, b))
    };
    let (a, b) = test(0)?;
    let (c, d) = test(90)?;
    assert_eq!(a, c);
    assert!(d[1] > b[1]);
    Ok(())
}

#[test]
fn trio_support_keeps_firing_without_following_into_danger() -> anyhow::Result<()> {
    let mut trio = Duo::new()?;
    trio.settings.game_mode = "trio_showdown".into();
    let enemy = ("enemy", 0.74);
    let ally = ("teammate", 0.68);
    let cube = ("power_cube", 0.65);
    let fight = trio.tick(1., &[enemy, ally, cube])?;
    assert_eq!(fight.reason, "Moving and firing");
    assert_eq!(fight.ability, Some("attack"));
    let regroup = trio.tick(1.1, &[enemy, ("teammate", 0.28)])?;
    assert_eq!(regroup.reason, "Moving toward an ally");
    let safe = trio.tick(1.2, &[enemy, cube, ("power_cube", 0.3)])?;
    assert_eq!(safe.reason, "power_cube");
    assert!(safe.direction.unwrap()[0] < 0.);
    Ok(())
}

#[test]
fn support_abandons_a_remembered_cube_when_the_lane_becomes_exposed() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    let pickup = duo.tick(1., &[("power_cube", 0.65)])?;
    assert_eq!(pickup.reason, "power_cube");
    let fight = duo.tick(1.1, &[("enemy", 0.74)])?;
    assert_eq!(fight.reason, "Moving and firing");
    assert_eq!(fight.ability, Some("attack"));
    Ok(())
}

#[test]
fn water_route_changes_with_the_active_brawler_on_the_same_frame() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    for row in Arc::make_mut(&mut duo.terrain.data).chunks_mut(256) {
        row[150..170].fill(4);
    }
    for (i, name) in ["Spike", "Eve", "Spike", "Alli", "Wendy"]
        .iter()
        .enumerate()
    {
        duo.settings.queue[0].brawler = (*name).into();
        let result = duo.tick(1. + i as f64, &[("power_cube", 0.75)])?;
        if *name == "Spike" {
            assert_ne!(result.reason, "power_cube");
        } else {
            assert_eq!(result.reason, "power_cube", "{name}");
            assert!(result.direction.unwrap()[0] > 0.99);
        }
    }
    Ok(())
}

#[test]
fn native_spike_super_drags_to_the_target_across_a_wall_in_landscape() -> anyhow::Result<()> {
    use alyp_engine::combat::{Combat, SimulatedTouch};
    let mut duo = Duo::new()?;
    duo.settings.queue[0].abilities = vec!["super".into()];
    duo.frame = Frame::bgr(640, 360, [0, 255, 255].repeat(640 * 360))?;
    for row in Arc::make_mut(&mut duo.terrain.data).chunks_mut(256) {
        row[135..139].fill(1);
    }
    let entry = &duo.settings.queue[0];
    let ratio = duo.frame.ratio();
    let [x, y] = duo.settings.controls["super"];
    for fraction in [0.25, 0.75] {
        let dx = entry.super_reach * fraction / ratio;
        let objects = [("player", 0.5), ("enemy", 0.5 + dx)].map(|(label, x)| Detection {
            label,
            point: [x, 0.5],
            score: 1.,
            bounds: [0.; 4],
        });
        let tick = Tick {
            frame: &duo.frame,
            objects: &objects,
            terrain: Some(&duo.terrain),
            entry,
            settings: &duo.settings,
            now: 1.,
            captured_at: 1.,
            mode: Mode::TeamShowdown,
        };
        let decision = Strategy::default().decide(&tick)?;
        assert!(decision.aim.is_none());
        let mut touch = SimulatedTouch::default();
        let mut combat = Combat::new(&duo.settings.controls);
        assert_eq!(
            combat.apply(&mut touch, &decision, &tick, || true)?,
            "super"
        );
        let cast = touch.actions.last().unwrap();
        assert_eq!(cast["ms"], 72);
        assert_eq!(cast["swipe"][0], json!([x, y]));
        let end = cast["swipe"][1][0].as_f64().unwrap();
        assert!((end - x - 0.09 * fraction / ratio).abs() < 1e-8);
        assert_eq!(cast["swipe"][1][1], y);
    }
    Ok(())
}

#[test]
fn peek_waits_for_a_clear_frame_and_leaves_lobs_alone() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    let rows = Arc::make_mut(&mut duo.terrain.data).chunks_mut(256);
    for row in rows.take(72) {
        row[148..152].fill(1);
    }
    let enemy = [("enemy", 0.74)];
    let peek = duo.tick(1., &enemy)?;
    assert_eq!(peek.reason, "Peeking around cover");
    assert!(peek.direction.unwrap()[1] > 0.);
    assert!(peek.ability.is_none());
    assert!(duo.tick(1.05, &enemy)?.aim.is_none());
    duo.settings.queue[0].lob = true;
    assert_eq!(duo.tick(1.1, &enemy)?.ability, Some("attack"));
    duo.settings.queue[0].lob = false;
    Arc::make_mut(&mut duo.terrain.data).fill(0);
    let clear = duo.tick(1.15, &enemy)?;
    assert_eq!(clear.ability, Some("attack"));
    assert_eq!(clear.aim, Some([1., 0.]));
    Ok(())
}

#[test]
fn support_takes_a_detour_to_an_uncontested_cube_behind_a_defender() -> anyhow::Result<()> {
    let mut duo = Duo::new()?;
    duo.settings.queue[0].retreat_range = 0.2;
    let detour = duo.tick(1., &[("enemy", 0.7), ("power_cube", 0.9)])?;
    assert_eq!(detour.reason, "power_cube");
    assert!(detour.path.iter().any(|p| (p[1] - 0.5).abs() > 0.1));
    assert!(detour.direction.unwrap()[1].abs() > 0.1);
    let clear = duo.tick(1.1, &[("power_cube", 0.9)])?;
    assert_eq!(clear.direction, Some([1., 0.]));
    Ok(())
}

#[test]
fn pam_closes_on_boxes_without_shortening_combat_range() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    game.settings.queue[0].brawler = "Pam".into();
    game.settings.queue[0].style = "balanced".into();
    let far = game.tick(1., &[("box", 0.7)])?;
    assert_eq!(far.reason, "Moving toward a box");
    assert_eq!(far.ability, None);
    assert_eq!(game.tick(1.1, &[("box", 0.6)])?.ability, Some("attack"));
    assert_eq!(game.tick(1.2, &[("enemy", 0.7)])?.ability, Some("attack"));
    Ok(())
}

#[test]
fn retreat_holds_fire_unless_enemy_or_both_allies_are_low() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    game.settings.game_mode = "trio_showdown".into();
    let actors = [("enemy", 0.75), ("teammate", 0.25), ("teammate", 0.375)];
    let bars = |enemy, ally| {
        let mut pixels = vec![0; 640 * 360 * 3];
        for (left, fill, color) in [
            (300, 10, [0, 200, 0]),
            (460, enemy, [0, 0, 220]),
            (140, 10, [230, 180, 0]),
            (220, ally, [230, 180, 0]),
        ] {
            for y in 120..124 {
                for x in left..left + fill {
                    let i = 3 * (640 * y + x);
                    pixels[i..i + 3].copy_from_slice(&color);
                }
            }
        }
        Frame::bgr(640, 360, pixels)
    };
    game.frame = bars(38usize, 38usize)?;
    game.tick(1., &actors)?;
    let safe = game.tick(1.1, &actors)?;
    assert_eq!(safe.reason, "Backing away");
    assert!(safe.ability.is_none());
    game.frame = bars(8, 38)?;
    assert_eq!(game.tick(1.2, &actors)?.ability, Some("attack"));
    game.frame = bars(38, 8)?;
    assert_eq!(game.tick(1.3, &actors)?.ability, Some("attack"));
    Ok(())
}

#[test]
fn balanced_pam_leads_by_default_and_respects_direct_aim() -> anyhow::Result<()> {
    let run = |extra: &str| -> anyhow::Result<_> {
        let mut game = Duo::new()?;
        game.settings = Settings::parse(&format!("[[queue]]\nbrawler='Pam'\n{extra}"))?;
        let enemy = [("enemy", 0.7)];
        let first = game.tick_at(1., &enemy, 0.5)?.aim.unwrap();
        let next = game.tick_at(1.1, &enemy, 0.51)?.aim.unwrap();
        Ok((first, next))
    };
    let (first, lead) = run("")?;
    let (initial, direct) = run("projectile_speed=0")?;
    assert_eq!(first, initial);
    assert!(lead[1] > direct[1]);
    Ok(())
}

#[test]
fn thunder_frogs_keep_the_intercept_distance_and_prefer_an_enemy_over_a_box() -> anyhow::Result<()>
{
    let mut game = Duo::new()?;
    game.settings =
        Settings::parse("[[queue]]\nbrawler='Thunder Frogs'\nreach=0.5\nprojectile_speed=0.6")?;
    game.tick(1., &[("enemy", 0.64)])?;
    let lead = game.tick(1.1, &[("enemy", 0.65)])?;
    let [dx, dy] = lead.attack_offset.unwrap();
    assert!(dx > 0.15 * game.frame.ratio() && dx < 0.5);
    assert!(dy.abs() < 1e-6);
    game.tick(2., &[("enemy", 0.75)])?;
    let edge = game.tick(2.1, &[("enemy", 0.77), ("box", 0.47)])?;
    assert_eq!(edge.target_label, Some("enemy"));
    assert!(edge.attack_offset.unwrap()[0] > 0.47);
    Ok(())
}

#[test]
fn leave_damage_before_collecting_or_healing() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    let cube = [("power_cube", 0.7)];
    let map = Arc::make_mut(&mut game.terrain.data);
    for row in map.chunks_mut(256).take(90).skip(54) {
        row[118..151].fill(12);
    }
    let exit = game.tick(1., &cube)?;
    assert_eq!(exit.reason, "Leaving damage zone");
    assert!(exit.direction.unwrap()[0] < 0.);
    assert!(exit.path.last().unwrap()[0] < 118. / 256.);
    Arc::make_mut(&mut game.terrain.data).fill(0);
    assert_eq!(game.tick(1.1, &cube)?.reason, "Leaving damage zone");
    assert_eq!(game.tick(1.6, &cube)?.reason, "power_cube");
    Ok(())
}

fn player_bar(fill: usize) -> anyhow::Result<Frame> {
    let mut pixels = vec![0; 640 * 360 * 3];
    for y in 120..124 {
        for x in 300..300 + fill {
            pixels[3 * (y * 640 + x) + 1] = 200;
        }
    }
    Frame::bgr(640, 360, pixels)
}

#[test]
fn damage_ring_survives_a_hidden_center_and_a_missed_frame_in_combat() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    let actors = [("enemy", 0.7), ("power_cube", 0.58)];
    let mask = Arc::make_mut(&mut game.terrain.data);
    for (i, pixel) in mask.iter_mut().enumerate() {
        let r = (i as f64 % 256. - 128.).hypot((i / 256) as f64 - 72.);
        if (5.0..=21.0).contains(&r) {
            *pixel = 12;
        }
    }
    let escape = game.tick(1., &actors)?;
    assert_eq!(escape.reason, "Leaving damage zone");
    assert!(escape.direction.unwrap()[0] < 0.);
    assert_eq!(escape.ability, Some("attack"));
    Arc::make_mut(&mut game.terrain.data).fill(0);
    let next = game.tick(1.1, &actors)?;
    assert_eq!(next.reason, escape.reason);
    assert_eq!(next.direction, escape.direction);
    assert_ne!(game.tick(1.6, &actors)?.reason, escape.reason);
    Ok(())
}

#[test]
fn small_repeated_damage_breaks_stationary_recovery_even_with_a_visible_foe() -> anyhow::Result<()>
{
    let mut game = Duo::new()?;
    let enemy = [("enemy", 0.91)];
    game.frame = player_bar(15)?;
    game.tick(1., &enemy)?;
    game.frame = player_bar(14)?;
    assert_ne!(game.tick(1.1, &enemy)?.reason, "Leaving damage zone");
    game.tick(1.55, &enemy)?;
    game.tick(1.95, &enemy)?;
    game.frame = player_bar(13)?;
    let exit = game.tick(2.1, &enemy)?;
    assert_eq!(exit.reason, "Leaving damage zone");
    assert!(exit.direction.is_some());
    assert_eq!(game.tick(2.4, &[])?.direction, exit.direction);
    assert_ne!(game.tick(3.2, &[])?.reason, exit.reason);
    Ok(())
}

#[test]
fn damage_during_recovery_moves_away_from_the_visible_attacker() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    let foe = [("enemy", 0.91)];
    game.frame = player_bar(14)?;
    game.tick(1., &foe)?;
    assert_eq!(game.tick(1.1, &foe)?.direction, None);
    game.frame = player_bar(9)?;
    let exit = game.tick(1.2, &foe)?;
    assert_eq!(exit.reason, "Leaving damage zone");
    assert!(exit.direction.unwrap()[0] < 0.);
    Ok(())
}

#[test]
fn damage_alongside_the_player_and_noisy_hp_do_not_force_escape() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    for row in Arc::make_mut(&mut game.terrain.data).chunks_mut(256) {
        row[132..150].fill(12);
    }
    assert_ne!(game.tick(1., &[])?.reason, "Leaving damage zone");
    Arc::make_mut(&mut game.terrain.data).fill(0);
    for (at, hp) in [(1.1, 15), (1.4, 14), (1.6, 15), (1.9, 14), (2.2, 14)] {
        game.frame = player_bar(hp)?;
        assert_ne!(game.tick(at, &[])?.reason, "Leaving damage zone");
    }
    Ok(())
}

#[test]
fn damage_escape_uses_a_narrow_exit_when_no_open_landing_exists() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    let mask = Arc::make_mut(&mut game.terrain.data);
    mask.fill(1);
    for row in mask.chunks_mut(256).take(80).skip(68) {
        row[117..142].fill(12);
        row[142..205].fill(0);
    }
    let exit = game.tick(1., &[])?;
    assert_eq!(exit.reason, "Leaving damage zone");
    assert!(exit.direction.unwrap()[0] > 0.);
    assert!(exit.path.last().unwrap()[0] >= 142. / 256.);
    Ok(())
}

#[test]
fn falling_health_after_a_fight_overrides_stationary_recovery() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    game.frame = player_bar(14)?;
    game.tick(1., &[("enemy", 0.7)])?;
    game.frame = player_bar(9)?;
    let exit = game.tick(1.1, &[])?;
    assert_eq!(exit.reason, "Leaving damage zone");
    assert!(exit.direction.is_some());
    assert_eq!(exit.ability, None);
    assert_eq!(game.tick(1.4, &[])?.direction, exit.direction);
    game.tick(2., &[])?;
    assert_eq!(game.tick(2.1, &[])?.reason, "Recovering health");
    Ok(())
}

#[test]
fn remember_bush_entry_without_shooting_at_a_missing_enemy() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    for row in Arc::make_mut(&mut game.terrain.data).chunks_mut(256) {
        row[149..160].fill(2);
    }
    game.tick(1., &[("enemy", 0.56)])?;
    game.tick(1.1, &[("enemy", 0.58)])?;
    let hidden = game.tick(1.2, &[])?;
    assert_eq!(hidden.reason, "Avoiding last known bush position");
    assert!(hidden.aim.is_none());
    assert!(hidden.direction.unwrap()[0] < 0.);
    for n in 1..=16 {
        let d = game.tick(1.2 + f64::from(n) * 0.1, &[])?;
        if n == 16 {
            assert_ne!(d.reason, hidden.reason);
        }
    }
    Ok(())
}

#[test]
fn bush_memory_survives_one_missing_terrain_read() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    Arc::make_mut(&mut game.terrain.data).fill(2);
    game.tick(1., &[("enemy", 0.59)])?;
    game.tick(1.1, &[("enemy", 0.59)])?;
    let hidden = game.tick(1.2, &[])?;
    assert_eq!(hidden.reason, "Avoiding last known bush position");
    Arc::make_mut(&mut game.terrain.data).fill(0);
    assert_eq!(game.tick(1.3, &[])?.reason, hidden.reason);
    Arc::make_mut(&mut game.terrain.data).fill(2);
    assert_eq!(game.tick(1.4, &[])?.reason, hidden.reason);
    Arc::make_mut(&mut game.terrain.data).fill(0);
    game.tick(1.5, &[])?;
    assert_ne!(game.tick(1.65, &[])?.reason, hidden.reason);
    Ok(())
}

#[test]
fn open_ground_and_reappearing_enemies_leave_no_bush_threat() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    let enemy = [("enemy", 0.59)];
    game.tick(1., &enemy)?;
    game.tick(1.1, &enemy)?;
    assert_ne!(
        game.tick(1.2, &[])?.reason,
        "Avoiding last known bush position"
    );
    Arc::make_mut(&mut game.terrain.data).fill(2);
    game.tick(1.3, &enemy)?;
    game.tick(1.4, &enemy)?;
    assert_eq!(
        game.tick(1.5, &[])?.reason,
        "Avoiding last known bush position"
    );
    game.tick(1.6, &enemy)?;
    assert_ne!(
        game.tick(1.7, &[])?.reason,
        "Avoiding last known bush position"
    );
    Ok(())
}

#[test]
fn heal_visible_allies_but_respect_cover_and_finishers() -> anyhow::Result<()> {
    let mut game = Duo::new()?;
    let mut pixels = vec![0; 640 * 360 * 3];
    for (left, fill, color) in [
        (220, 10, [230, 180, 0]),
        (380, 40, [230, 180, 0]),
        (460, 7, [0, 0, 220]),
    ] {
        for y in 120..124 {
            for x in left..left + fill {
                let i = 3 * (y * 640 + x);
                pixels[i..i + 3].copy_from_slice(&color);
            }
        }
    }
    game.frame = Frame::bgr(640, 360, pixels)?;
    let hurt = ("teammate", 0.375);
    let full = ("teammate", 0.625);
    for name in ["Byron", "Poco", "Berry", "Doug"] {
        game.settings.queue[0].brawler = name.into();
        let action = game.tick(1., &[full, hurt])?;
        assert_eq!(action.target_label, Some("teammate"), "{name}");
        assert!(action.aim.unwrap()[0] < 0.);
    }
    game.settings.queue[0].brawler = "Wendy".into();
    assert_eq!(game.tick(1.1, &[hurt])?.aim, None);
    assert_eq!(
        game.tick(1.2, &[hurt, ("enemy", 0.18)])?.target_label,
        Some("teammate")
    );
    game.settings.queue[0].brawler = "Byron".into();
    assert_eq!(
        game.tick(1.3, &[hurt, ("enemy", 0.75)])?.target_label,
        Some("enemy")
    );
    assert_eq!(
        game.tick(1.4, &[full, ("teammate_indicator", 0.375)])?.aim,
        None
    );
    for row in Arc::make_mut(&mut game.terrain.data).chunks_mut(256) {
        row[110] = 1;
    }
    assert_eq!(game.tick(1.5, &[hurt])?.aim, None);
    Ok(())
}
