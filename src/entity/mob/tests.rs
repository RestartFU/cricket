use super::*;
use rand::{SeedableRng, rngs::StdRng};

#[test]
fn all_mob_definitions_are_addressable() {
    assert_eq!(MobKind::ALL.len(), 15);
    for &kind in MobKind::ALL {
        let def = kind.definition();
        assert_eq!(MobKind::from_identifier(def.identifier), Some(kind));
        assert!(kind.spawn_egg().ends_with("_spawn_egg"));
        let mob = Mob::new(kind, [0.; 3]);
        assert_eq!(mob.living.health.max(), def.health);
    }
    assert_eq!(
        MobKind::from_identifier("minecraft:evoker"),
        Some(MobKind::Evoker)
    );
    assert_eq!(MobKind::Evoker.spawn_egg(), "minecraft:evoker_spawn_egg");
}

#[test]
fn dormant_mobs_ignore_harm_and_aging() {
    let policy = MobPolicy {
        disable_creatures: true,
        ..Default::default()
    };
    assert!(policy.allows(MobKind::Zombie, SpawnRoute::SpawnEgg));
    let mut animal = Mob::new(MobKind::Cow, [0.; 3]);
    animal.set_baby(true);
    assert_eq!(
        animal.hurt(2., DamageSource::Attack, Some(12), &policy),
        None
    );
    animal.tick(
        &|_| false,
        &policy,
        &[],
        Difficulty::Normal,
        0,
        &mut StdRng::seed_from_u64(1),
    );
    assert_eq!(animal.body.position, [0.; 3]);
    assert_eq!(animal.age, -24000);
    assert!(animal.feed("wheat", &policy).is_none());
}

#[test]
fn feed_splits_stack_and_breed_inherits() {
    let policy = MobPolicy::default();
    let mut sheep = Mob::new(MobKind::Sheep, [1., 4., 1.]);
    sheep.colour = 4;
    sheep.set_stack_size(3);
    let mut mate = sheep
        .feed("minecraft:wheat", &policy)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(mate.stack_size(), 2);
    assert_eq!(sheep.stack_size(), 1);
    let rest = mate.feed("wheat", &policy).unwrap();
    assert_eq!(rest[0].stack_size(), 1);
    let (mut baby, xp) = sheep
        .breed(&mut mate, &policy, &mut StdRng::seed_from_u64(5))
        .unwrap();
    assert!(baby.baby());
    assert_eq!(baby.colour, 4);
    assert!((1..=7).contains(&xp));
    assert!(sheep.feed("wheat", &policy).is_none());
    assert!(baby.feed("wheat", &policy).is_some());
    assert_eq!(baby.age, -21600);
}

#[test]
fn merging_preserves_weakest_health_and_one_kill_credit() {
    let policy = MobPolicy {
        stacking: Some(Stacking::default()),
        ..Default::default()
    };
    let mut a = Mob::new(MobKind::Zombie, [0.; 3]);
    let mut b = a.clone();
    b.living.health.add(-6.);
    b.player_hurt_ticks = 27;
    b.last_player = Some(11);
    assert!(a.merge(&b, &policy));
    assert_eq!(a.stack_size(), 2);
    assert_eq!(a.living.health.current(), 14.);
    assert_eq!(a.last_player, Some(11));
    assert!(!a.merge(&b, &policy));
    assert_eq!(a.split_remainder().unwrap().living.health.current(), 20.);
}

#[test]
fn target_memory_expires_after_sixty_unseen_ticks() {
    let mut mob = Mob::new(MobKind::Blaze, [0.; 3]);
    let mut player = Target::player(7, [10., 0., 0.]);
    player.visible = false;
    mob.target = Some(7);
    let mut rng = StdRng::seed_from_u64(1);
    for _ in 0..60 {
        mob.tick(
            &|[_, y, _]: [i32; 3]| y < 0,
            &MobPolicy::default(),
            &[player],
            Difficulty::Normal,
            0,
            &mut rng,
        );
        assert_eq!(mob.target, Some(7));
    }
    mob.tick(
        &|[_, y, _]: [i32; 3]| y < 0,
        &MobPolicy::default(),
        &[player],
        Difficulty::Normal,
        0,
        &mut rng,
    );
    assert_eq!(mob.target, None);
}

#[test]
fn charging_creeper_respects_griefing_policy() {
    let mut mob = Mob::new(MobKind::Creeper, [0.; 3]);
    mob.target = Some(7);
    mob.charged = true;
    let target = Target::player(7, [1., 0., 0.]);
    let mut rng = StdRng::seed_from_u64(5);
    let policy = MobPolicy {
        disable_griefing: true,
        ..Default::default()
    };
    for i in 1..=30 {
        let action = mob.tick(
            &|[_, y, _]: [i32; 3]| y < 0,
            &policy,
            &[target],
            Difficulty::Normal,
            0,
            &mut rng,
        );
        assert_eq!(
            action,
            (i == 30).then_some(MobAction::Explode {
                power: 6.,
                break_blocks: false
            })
        );
    }
}

#[test]
fn slime_chunk_distribution_and_end_density() {
    let count = (0..100)
        .flat_map(|x| (0..100).map(move |z| slime_chunk(x, z)))
        .filter(|v| *v)
        .count();
    assert!((800..=1200).contains(&count));
    let site = SpawnSite {
        pos: [0; 3],
        dimension: 2,
        surface: true,
        light: 15,
        tags: &["the_end"],
        below: "end_stone",
        difficulty: Difficulty::Normal,
        nearest_distance: 27.,
    };
    let mut rng = StdRng::seed_from_u64(7);
    let spawner = NaturalSpawner::default();
    assert_eq!(
        spawner.select(site, &MobPolicy::default(), 0, |_| (6, 0), &mut rng),
        Some((MobKind::Enderman, 2))
    );
    assert_eq!(
        spawner.select(site, &MobPolicy::default(), 200, |_| (0, 0), &mut rng),
        None
    );
}
