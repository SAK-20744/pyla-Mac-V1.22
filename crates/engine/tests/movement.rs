use alyp_engine::{
    frame::Frame,
    settings::Settings,
    strategy::{Decision, Mode, Strategy, Tick},
    vision::{Detection, Terrain},
};
use std::sync::Arc;

fn support_settings() -> anyhow::Result<Settings> {
    Settings::parse(
        "game_mode = 'duo_showdown'
         default_playstyle = 'support'
         [[queue]]
         brawler = 'Spike'
         reach = 0.4537
         retreat_range = 0.33
         projectile_speed = 0.48",
    )
}

struct Arena {
    settings: Settings,
    strategy: Strategy,
    frame: Frame,
    terrain: Terrain,
}

impl Arena {
    fn new() -> anyhow::Result<Self> {
        Ok(Self {
            settings: support_settings()?,
            strategy: Strategy::default(),
            frame: Frame::bgr(640, 360, vec![0; 640 * 360 * 3])?,
            terrain: Terrain {
                w: 256,
                h: 144,
                data: Arc::new(vec![0; 256 * 144]),
            },
        })
    }

    fn tick(&mut self, now: f64, actors: &[(&'static str, f64)]) -> anyhow::Result<Decision> {
        self.tick_at(now, actors, 0.5)
    }

    fn tick_at(
        &mut self,
        now: f64,
        actors: &[(&'static str, f64)],
        y: f64,
    ) -> anyhow::Result<Decision> {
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
            mode: Mode::resolve(&self.settings.game_mode, true, &objects),
        })?;
        self.strategy.movement(decision.direction, now);
        Ok(decision)
    }
}

#[test]
fn support_regroups_and_leads_crossing_targets() -> anyhow::Result<()> {
    let mut support = Arena::new()?;
    let mut balanced = Arena::new()?;
    let entry = &mut balanced.settings.queue[0];
    entry.style = "balanced".into();
    entry.retreat_range = 0.2787;
    entry.projectile_speed = 0.;
    let far = [("enemy", 0.85), ("teammate", 0.25)];
    assert_eq!(balanced.tick(1., &far)?.reason, "Closing distance");
    assert_eq!(support.tick(1., &far)?.reason, "Moving toward an ally");
    let close = [("enemy", 0.68)];
    assert_eq!(balanced.tick(2., &close)?.reason, "Moving and firing");
    assert_eq!(support.tick(2., &close)?.reason, "Backing away");
    let crossing = [("enemy", 0.7)];
    balanced.tick(3., &crossing)?;
    support.tick(3., &crossing)?;
    let direct = balanced.tick_at(3.1, &crossing, 0.51)?.aim.unwrap();
    let lead = support.tick_at(3.1, &crossing, 0.51)?.aim.unwrap();
    assert!(lead[1] > direct[1] && lead[0] > 0.);
    Ok(())
}

#[test]
fn preserves_a_clear_target_on_near_ties_and_releases_it_out_of_range() -> anyhow::Result<()> {
    let mut game = Arena::new()?;
    game.settings.queue[0].projectile_speed = 0.;
    for i in 0..20 {
        let drift = if i % 2 == 0 { 0.002 } else { -0.002 };
        let pair = [("enemy", 0.29 + drift), ("enemy", 0.71 + drift)];
        assert!(game.tick(1. + i as f64 / 20., &pair)?.aim.unwrap()[0] < 0.);
    }
    let next = game.tick(2., &[("enemy", 0.22), ("enemy", 0.71)])?;
    assert!(next.aim.unwrap()[0] > 0.);
    let closer = game.tick(2.05, &[("enemy", 0.38), ("enemy", 0.71)])?;
    assert!(closer.aim.unwrap()[0] < 0.);
    Ok(())
}

#[test]
fn support_fires_at_clear_target_when_lead_exceeds_reach() -> anyhow::Result<()> {
    let mut duo = Arena::new()?;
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
fn support_keeps_moving_with_a_distant_enemy_and_a_nearby_ally() -> anyhow::Result<()> {
    for mode in ["duo_showdown", "trio_showdown", "auto"] {
        let mut game = Arena::new()?;
        game.settings.game_mode = mode.into();
        let objects = [("enemy", 0.86), ("teammate", 0.44), ("box", 0.19)];
        for i in 0..600 {
            let frame = game.tick(1. + i as f64 / 20., &objects)?;
            assert!(frame.direction.is_some(), "{mode}, frame {i}");
            if i == 0 {
                assert_eq!(frame.reason, "Moving toward a box");
                assert!(frame.direction.unwrap()[0] < 0.);
            }
            assert_ne!(frame.reason, "Closing distance");
        }
        let open = game.tick(32., &objects[..2])?;
        assert_eq!(open.reason, "Exploring");
        assert!(open.direction.is_some());
    }
    Ok(())
}

#[test]
fn automatic_mode_respects_the_detected_game() {
    assert!(Mode::resolve("duo_showdown", false, &[]) == Mode::TeamShowdown);
    assert!(Mode::resolve("trio_showdown", false, &[]) == Mode::TeamShowdown);
    assert!(Mode::resolve("solo_showdown", true, &[]) == Mode::Showdown);
    assert!(Mode::resolve("brawl_ball", true, &[]) == Mode::Ball);
    assert!(Mode::resolve("auto", false, &[]) == Mode::Auto);
}

#[test]
fn movement_ignores_flicker_but_follows_a_confirmed_turn() -> anyhow::Result<()> {
    for fps in [10, 20, 30, 60] {
        let mut game = Arena::new()?;
        for i in 0..fps {
            let x = if i % 2 == 0 { 0.7 } else { 0.3 };
            let at = 1. + i as f64 / fps as f64;
            let turn = game.tick(at, &[("teammate", x)])?;
            assert_eq!(turn.direction, Some([1., 0.]), "{fps} fps, frame {i}");
        }
        let mut turned = false;
        for i in 0..=fps {
            let at = 2. + i as f64 / fps as f64;
            let dir = game.tick(at, &[("teammate", 0.3)])?.direction.unwrap();
            if dir[0] < 0. {
                if !turned {
                    assert!(at <= 2.15);
                }
                turned = true;
            } else {
                assert!(!turned);
            }
        }
        assert!(turned);
    }
    Ok(())
}

#[test]
fn movement_ignores_small_aim_noise_and_releases_on_stop_or_gap() -> anyhow::Result<()> {
    let mut game = Arena::new()?;
    let ally = [("teammate", 0.7)];
    let first = game.tick(1., &ally)?.direction;
    for i in 1..=20 {
        let y = if i % 2 == 0 { 0.49 } else { 0.51 };
        assert_eq!(
            game.tick_at(1. + i as f64 / 20., &ally, y)?.direction,
            first
        );
    }
    let left = [("teammate", 0.3)];
    assert!(game.tick(2.5, &left)?.direction.unwrap()[0] < 0.);
    game.strategy.movement(None, 2.52);
    assert_eq!(game.tick(2.55, &ally)?.direction, first);
    Ok(())
}

#[test]
fn alternating_ally_offsets_settle_and_steady_turns_still_track() -> anyhow::Result<()> {
    for fps in [10, 20, 60] {
        let mut game = Arena::new()?;
        let ally = [("teammate", 0.7)];
        let mut prior = None;
        let mut changes = 0;
        for i in 0..fps {
            let y = if i % 2 == 0 { 0.45 } else { 0.55 };
            let at = 1. + i as f64 / fps as f64;
            let d = game.tick_at(at, &ally, y)?.direction;
            if d != prior {
                changes += 1;
            }
            prior = d;
        }
        assert!(changes < 7, "{fps} fps, {changes} changes");
        for i in 0..=fps / 2 {
            let at = 2. + i as f64 / fps as f64;
            prior = game.tick_at(at, &ally, 0.7)?.direction;
        }
        assert!(prior.unwrap()[1] > 0.4);
    }
    Ok(())
}

#[test]
fn urgent_turns_never_wait_for_direction_confirmation() -> anyhow::Result<()> {
    let mut game = Arena::new()?;
    let right = [("teammate", 0.7)];
    let left = [("teammate", 0.3)];
    assert!(game.tick(1., &right)?.direction.unwrap()[0] > 0.);
    let flee = game.tick(1.02, &[("enemy", 0.56)])?;
    assert_eq!(flee.reason, "Backing away");
    assert!(flee.direction.unwrap()[0] < 0.);
    assert!(game.tick(1.04, &right)?.direction.unwrap()[0] > 0.);
    for row in Arc::make_mut(&mut game.terrain.data).chunks_mut(256) {
        row[134..138].fill(1);
    }
    assert!(game.tick(1.06, &left)?.direction.unwrap()[0] < 0.);
    Ok(())
}

#[test]
fn zero_retreat_setting_uses_the_brawler_range_for_approaches() -> anyhow::Result<()> {
    let mut game = Arena::new()?;
    let reach = 0.15741;
    game.settings.queue[0].reach = reach;
    game.settings.queue[0].retreat_range = 0.;
    let enemy = |gap| ("enemy", 0.5 + (reach * 0.45 + gap) * 9. / 16.);
    game.tick(1., &[enemy(0.04)])?;
    assert_eq!(game.tick(1.1, &[enemy(0.02)])?.reason, "Backing away");
    assert_ne!(game.tick(1.2, &[enemy(0.05)])?.reason, "Backing away");
    Ok(())
}

#[test]
fn support_finishes_a_cube_pickup_through_a_brief_dropout() -> anyhow::Result<()> {
    let mut duo = Arena::new()?;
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
    duo.tick(3., &[mate, cube])?;
    for row in Arc::make_mut(&mut duo.terrain.data).chunks_mut(256) {
        row[134..138].fill(1);
    }
    let blocked = duo.tick(3.05, &[mate])?;
    assert_eq!(blocked.reason, "Moving toward an ally");
    assert!(blocked.direction.unwrap()[0] < 0.);
    Ok(())
}

#[test]
fn ally_follow_uses_continuous_screen_angles() -> anyhow::Result<()> {
    let mut duo = Arena::new()?;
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
    let mut duo = Arena::new()?;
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
