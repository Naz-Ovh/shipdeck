use super::*;

/// `day` doubles as the build day, so a higher number is newer.
fn id(day: u32) -> String {
    format!("v0.1.{day}-abc{day:04}-202610{day:02}.120000")
}

fn entry(day: u32, kind: Kind, backup: bool, current: bool) -> ReleaseEntry {
    let id = id(day);
    ReleaseEntry {
        name: ReleaseName::parse(&id),
        id,
        kind,
        current,
        size_bytes: Some(match kind {
            Kind::Open => 100 * 1024,
            Kind::Compressed => 40 * 1024,
        }),
        backup,
        manifest: None,
    }
}

/// `open` days have a folder and a backup; `backups`
/// days have only their tarball.
fn listing(open: &[u32], backups: &[u32], current: Option<u32>) -> Listing {
    listing_of(open, backups, current, &[])
}

/// Like [`listing`]; `without_backup` are open releases that have none, as
/// when `keep.compressed` is 0.
fn listing_of(
    open: &[u32],
    backups: &[u32],
    current: Option<u32>,
    without_backup: &[u32],
) -> Listing {
    let mut entries = Vec::new();
    for day in open {
        let backup = !without_backup.contains(day);
        entries.push(entry(*day, Kind::Open, backup, current == Some(*day)));
    }
    for day in backups {
        entries.push(entry(*day, Kind::Compressed, true, false));
    }
    by_newest(&mut entries);
    Listing {
        current: current.map(id),
        entries,
    }
}

fn keep(open: usize, compressed: usize) -> Keep {
    Keep { open, compressed }
}

#[test]
fn nothing_to_do_within_limits() {
    let listing = listing(&[1, 2, 3], &[], Some(3));
    assert!(plan_rotation(&listing, keep(5, 15)).is_empty());
}

#[test]
fn closes_beyond_open_and_drops_beyond_compressed() {
    // 7 open (current = newest), 2 backups only, keep 5 + 3.
    let listing = listing(&[3, 4, 5, 6, 7, 8, 9], &[1, 2], Some(9));
    let plan = plan_rotation(&listing, keep(5, 3));
    // 4 and 3 leave the open tier; their backups stay.
    assert_eq!(plan.close, [id(4), id(3)]);
    assert_eq!(plan.drop_open, Vec::<String>::new());
    // Backups afterwards, newest first: 4, 3, 2 kept; 1 dropped.
    assert_eq!(plan.drop_backup, [id(1)]);
}

#[test]
fn an_open_release_too_old_for_a_backup_goes_with_its_backup() {
    let listing = listing(&[1, 5, 6], &[2, 3, 4], Some(6));
    let plan = plan_rotation(&listing, keep(2, 3));
    // Open 1 leaves; backups would be 4, 3, 2, 1 → 1 is past the limit.
    assert_eq!(plan.close, Vec::<String>::new());
    assert_eq!(plan.drop_open, [id(1)]);
    assert_eq!(plan.drop_backup, [id(1)]);
}

#[test]
fn an_open_release_without_a_backup_goes_when_it_leaves_the_open_tier() {
    let listing = listing_of(&[1, 2, 3], &[], Some(3), &[1]);
    let plan = plan_rotation(&listing, keep(1, 5));
    assert_eq!(plan.close, [id(2)]);
    assert_eq!(plan.drop_open, [id(1)]);
}

#[test]
fn keeping_no_backups_deletes_what_leaves_the_open_tier() {
    let listing = listing_of(&[1, 2, 3], &[], Some(3), &[1, 2, 3]);
    let plan = plan_rotation(&listing, keep(2, 0));
    assert_eq!(plan.drop_open, [id(1)]);
    assert!(plan.drop_backup.is_empty() && plan.close.is_empty());
}

#[test]
fn current_is_kept_after_rolling_back_to_an_older_release() {
    let listing = listing(&[1, 2, 3, 4], &[], Some(1));
    let plan = plan_rotation(&listing, keep(2, 10));
    // Current (1) plus the newest other one (4) stay open.
    assert_eq!(plan.close, [id(3), id(2)]);
    assert!(!plan.close.contains(&id(1)));
}
