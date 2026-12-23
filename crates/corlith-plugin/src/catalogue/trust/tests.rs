//! What somebody with the server, the network or a stolen key can and cannot make a site take.

use super::*;
use crate::catalogue::FORMAT;
use crate::catalogue::tests::entry;
use crate::generate_keypair;

struct Key(SigningKey, String);

fn key() -> Key {
    let (secret, public) = generate_keypair();
    Key(secret, public)
}

/// A list made under charter `charter` with its own number, and a statement beside it.
fn list(charter: u64, sequence: u64, by: &[&Key], beside: Option<&Charter>) -> SignedCatalogue {
    named("a", charter, sequence, by, beside)
}

fn named(
    name: &str,
    charter: u64,
    sequence: u64,
    by: &[&Key],
    beside: Option<&Charter>,
) -> SignedCatalogue {
    let catalogue = Catalogue {
        format: FORMAT,
        name: name.into(),
        charter,
        sequence,
        issued_at: 1,
        withdrawn_publishers: Vec::new(),
        publishers: Vec::new(),
        plugins: Vec::new(),
    };
    signed_list(&catalogue, by, beside)
}

fn signed_list(catalogue: &Catalogue, by: &[&Key], beside: Option<&Charter>) -> SignedCatalogue {
    let secrets: Vec<SigningKey> = by.iter().map(|key| key.0.clone()).collect();
    SignedCatalogue::sign(catalogue, &secrets, beside.cloned()).expect("signs")
}

fn charter(reserve: &Key, number: u64, keys: &[&Key]) -> Charter {
    let keys: Vec<String> = keys.iter().map(|key| key.1.clone()).collect();
    Charter::sign(&reserve.0, &keys, number, 0)
}

fn anchors(working: &[&Key], reserve: &[&Key]) -> Anchors {
    let all = |keys: &[&Key]| keys.iter().map(|key| key.1.clone()).collect();
    Anchors {
        working: all(working),
        charter: 0,
        reserve: all(reserve),
    }
}

fn site(working: &Key, reserve: &Key) -> Trust {
    Trust::new(anchors(&[working], &[reserve]), Kept::default())
}

fn refusal(trust: &mut Trust, file: &SignedCatalogue) -> Refusal {
    trust.accept(file).expect_err("refused")
}

#[test]
fn only_a_working_key_can_sign_a_list() {
    let (work, reserve, stranger) = (key(), key(), key());
    let mut site = site(&work, &reserve);
    for wrong in [&stranger, &reserve] {
        let file = list(0, 1, &[wrong], None);
        assert_eq!(refusal(&mut site, &file), Refusal::NotSigned);
    }
    let accepted = site.accept(&list(0, 1, &[&stranger, &work], None));
    assert_eq!(accepted.expect("taken").signed_by, work.1);
    let mut changed = list(0, 2, &[&work], None);
    changed.catalogue = changed.catalogue.replace("\"a\"", "\"b\"");
    assert_eq!(refusal(&mut site, &changed), Refusal::NotSigned);
    // Another's signature under the name of the key that counts.
    let mut borrowed = list(0, 3, &[&stranger], None);
    borrowed.signatures[0].key.clone_from(&work.1);
    assert_eq!(refusal(&mut site, &borrowed), Refusal::NotSigned);
    let mut nobody = Trust::new(anchors(&[], &[&reserve]), Kept::default());
    let file = list(0, 1, &[&work], None);
    assert_eq!(refusal(&mut nobody, &file), Refusal::NoKeys);
}

#[test]
fn a_site_never_goes_back() {
    let (work, reserve) = (key(), key());
    let mut site = site(&work, &reserve);
    let five = list(0, 5, &[&work], None);
    site.accept(&five).expect("taken");
    site.accept(&five).expect("the same again");
    let four = list(0, 4, &[&work], None);
    assert_eq!(refusal(&mut site, &four), Refusal::Older);
    let other = named("b", 0, 5, &[&work], None);
    assert_eq!(refusal(&mut site, &other), Refusal::Changed);
    // A refusal changes nothing: what was refused is not remembered as the newest.
    site.accept(&list(0, 6, &[&work], None)).expect("newer");
    assert_eq!(
        site.read_again(&five).expect_err("not the last"),
        Refusal::Older
    );
}

#[test]
fn a_planned_change_has_both_keys_for_a_while() {
    let (old, new, reserve) = (key(), key(), key());
    let mut site = site(&old, &reserve);
    site.accept(&list(0, 5, &[&old], None)).expect("before");
    let both = charter(&reserve, 10, &[&old, &new]);
    site.accept(&list(10, 1, &[&old, &new], Some(&both)))
        .expect("both");
    site.accept(&list(10, 2, &[&new], Some(&both)))
        .expect("the new one");
    // A list from before the change, by the key that still counts, is an old one.
    let before = list(0, 99, &[&old], None);
    assert_eq!(refusal(&mut site, &before), Refusal::Older);
    // Also where only the reserve's word has arrived, and no list made under it.
    let mut told = self::site(&old, &reserve);
    told.accept(&list(0, 5, &[&old], None)).expect("before");
    let nobodys = list(10, 1, &[&key()], Some(&both));
    assert_eq!(refusal(&mut told, &nobodys), Refusal::NotSigned);
    assert_eq!(refusal(&mut told, &before), Refusal::Older);
    let one = charter(&reserve, 20, &[&new]);
    site.accept(&list(20, 1, &[&new], Some(&one)))
        .expect("the new one alone");
    let gone = list(20, 2, &[&old], None);
    assert_eq!(refusal(&mut site, &gone), Refusal::NotSigned);
    // A site that was off all the time follows in one step.
    let mut late = self::site(&old, &reserve);
    late.accept(&list(20, 1, &[&new], Some(&one)))
        .expect("late");
}

#[test]
fn after_a_theft_the_reserve_recovers_in_one_step() {
    let (work, reserve, new, thiefs) = (key(), key(), key(), key());
    let mut site = site(&work, &reserve);
    // The thief uses up the numbers. Nothing can stop that before the reserve speaks.
    let theirs = named("evil", 0, u64::MAX, &[&work], None);
    site.accept(&theirs).expect("taken");
    let recovery = charter(&reserve, 7, &[&new]);
    let file = list(7, 1, &[&new], Some(&recovery));
    assert_eq!(site.accept(&file).expect("recovered").signed_by, new.1);
    for charter in [0, 7, 8] {
        let again = named("evil", charter, u64::MAX, &[&work, &thiefs], None);
        assert_eq!(refusal(&mut site, &again), Refusal::NotSigned);
    }
    site.accept(&list(7, 2, &[&new], None)).expect("goes on");
}

/// Review 53, BD1.
#[test]
fn attack_a_key_the_reserve_named_cannot_end_the_reserve() {
    let (work, reserve, next, last) = (key(), key(), key(), key());
    let mut site = site(&work, &reserve);
    let first = charter(&reserve, 7, &[&next]);
    site.accept(&list(7, 1, &[&next], Some(&first)))
        .expect("recovered");
    // Stolen in turn, it signs statements of its own.
    let theirs = charter(&next, 8, &[&next]);
    let file = list(8, 1, &[&next], Some(&theirs));
    assert!(site.accept(&file).is_err());
    assert_eq!(site.kept().charter.as_ref(), Some(&first));
    let second = charter(&reserve, 9, &[&last]);
    site.accept(&list(9, 1, &[&last], Some(&second)))
        .expect("again");
    let stolen = list(9, 2, &[&next], None);
    assert_eq!(refusal(&mut site, &stolen), Refusal::NotSigned);
}

/// Review 53, BD2: whatever the stolen key said before, and in any order of arrival.
#[test]
fn attack_a_stolen_key_cannot_spoil_the_key_that_replaces_it() {
    let (work, reserve, next) = (key(), key(), key());
    let recovery = charter(&reserve, 7, &[&next]);
    let good = list(7, 1, &[&next], Some(&recovery));
    let theirs = [
        list(0, u64::MAX, &[&work], Some(&charter(&work, 99, &[&next]))),
        list(99, 1, &[&work], Some(&charter(&work, 99, &[&work, &next]))),
        list(7, u64::MAX, &[&work], Some(&recovery)),
    ];
    for evil in &theirs {
        let mut before = site(&work, &reserve);
        let _ = before.accept(evil);
        before.accept(&good).expect("after what the thief said");
        let mut after = site(&work, &reserve);
        after.accept(&good).expect("recovered");
        assert!(after.accept(evil).is_err());
        after.accept(&good).expect("and stays so");
    }
}

#[test]
fn the_highest_charter_wins_in_any_order() {
    let (work, reserve, a, b) = (key(), key(), key(), key());
    let (older, newer) = (charter(&reserve, 5, &[&a]), charter(&reserve, 6, &[&b]));
    let mut site = site(&work, &reserve);
    site.accept(&list(6, 1, &[&b], Some(&newer)))
        .expect("newer");
    let back = list(5, 9, &[&a], Some(&older));
    assert_eq!(refusal(&mut site, &back), Refusal::NotSigned);
    // Another statement under the same number is not heard either.
    let same = charter(&reserve, 6, &[&a]);
    assert_eq!(
        refusal(&mut site, &list(6, 2, &[&a], Some(&same))),
        Refusal::NotSigned
    );
}

#[test]
fn a_charter_counts_even_when_the_list_does_not() {
    let (work, reserve, new, stranger) = (key(), key(), key(), key());
    let mut site = site(&work, &reserve);
    let recovery = charter(&reserve, 7, &[&new]);
    let file = list(7, 1, &[&stranger], Some(&recovery));
    assert_eq!(refusal(&mut site, &file), Refusal::NotSigned);
    let stolen = list(0, 2, &[&work], None);
    assert_eq!(refusal(&mut site, &stolen), Refusal::NotSigned);
}

#[test]
fn a_charter_cannot_be_forged_or_changed() {
    let (work, reserve, stranger) = (key(), key(), key());
    let good = charter(&reserve, 7, &[&work]);
    let mut other_keys = good.clone();
    other_keys.keys = vec![stranger.1.clone()];
    let mut more_keys = good.clone();
    more_keys.keys.push(stranger.1.clone());
    let mut other_number = good.clone();
    other_number.number = 8;
    let mut other_name = charter(&stranger, 7, &[&stranger]);
    other_name.by.clone_from(&reserve.1);
    let mut nobody = good.clone();
    nobody.keys.clear();
    let many: Vec<Key> = (0..=MAX_KEYS).map(|_| key()).collect();
    let many = charter(&reserve, 7, &many.iter().collect::<Vec<_>>());
    let by_stranger = charter(&stranger, 7, &[&stranger]);
    for bad in [
        other_keys,
        more_keys,
        other_number,
        other_name,
        nobody,
        many,
        by_stranger,
    ] {
        let mut site = site(&work, &reserve);
        let file = list(bad.number, 1, &[&stranger, &work], Some(&bad));
        assert!(site.accept(&file).is_err());
        assert!(site.kept().charter.is_none(), "{bad:?}");
    }
    // Nor by writing it into what the site has kept.
    let forged = Kept {
        charter: Some(charter(&stranger, 7, &[&stranger])),
        ..Kept::default()
    };
    let mut changed = Trust::new(anchors(&[&work], &[&reserve]), forged);
    let theirs = list(7, 1, &[&stranger], None);
    assert_eq!(refusal(&mut changed, &theirs), Refusal::NotSigned);
    // A signature over a list is none over a statement, and the other way.
    let mut file = list(0, 1, &[&work], None);
    file.catalogue = String::from_utf8_lossy(&charter(&work, 1, &[&work]).message()).into_owned();
    file.signatures[0].signature = charter(&work, 1, &[&work]).signature;
    assert_eq!(
        refusal(&mut site(&work, &reserve), &file),
        Refusal::NotSigned
    );
}

#[test]
fn a_list_cannot_begin_a_new_count_by_itself() {
    let (work, reserve) = (key(), key());
    let mut site = site(&work, &reserve);
    let ahead = refusal(&mut site, &list(3, 1, &[&work], None));
    assert!(matches!(ahead, Refusal::Unreadable { .. }), "{ahead}");
    assert!(site.kept().seen.is_none());
}

#[test]
fn a_corlith_release_may_bring_the_new_keys() {
    let (work, reserve, new, new_reserve) = (key(), key(), key(), key());
    let mut before = site(&work, &reserve);
    let recovery = charter(&reserve, 7, &[&new]);
    let file = list(7, 5, &[&new], Some(&recovery));
    before.accept(&file).expect("recovered");
    // The next release has the new key and another reserve, and the same number.
    let mut release = anchors(&[&new], &[&new_reserve]);
    release.charter = 7;
    let mut after = Trust::new(release.clone(), before.kept().clone());
    after.read_again(&file).expect("the list stays");
    let older = list(7, 4, &[&new], None);
    assert_eq!(refusal(&mut after, &older), Refusal::Older);
    after
        .accept(&list(7, 6, &[&new], Some(&recovery)))
        .expect("goes on");
    // The former reserve has no say there.
    let theirs = charter(&reserve, 99, &[&work]);
    assert!(after.accept(&list(99, 1, &[&work], Some(&theirs))).is_err());
    // A new site of that release needs no statement.
    Trust::new(release, Kept::default())
        .accept(&list(7, 6, &[&new], None))
        .expect("from the start");
    // Back to the Corlith before: the stolen key stays out.
    let mut back = Trust::new(anchors(&[&work], &[&reserve]), after.kept().clone());
    assert_eq!(
        refusal(&mut back, &list(0, 9, &[&work], None)),
        Refusal::NotSigned
    );
}

/// Review 53, BD6.
#[test]
fn a_withdrawn_version_stays_so_until_the_keys_change() {
    let (work, reserve, new) = (key(), key(), key());
    let mut site = site(&work, &reserve);
    let make = |charter, sequence, reason: Option<&str>, by: &Key, beside: Option<&Charter>| {
        let mut catalogue = Catalogue {
            format: FORMAT,
            name: "a".into(),
            charter,
            sequence,
            issued_at: 1,
            withdrawn_publishers: Vec::new(),
            publishers: Vec::new(),
            plugins: vec![entry()],
        };
        catalogue.plugins[0].versions[0].withdrawn = reason.map(str::to_owned);
        signed_list(&catalogue, &[by], beside)
    };
    let why = |accepted: Accepted| accepted.catalogue.plugins[0].versions[0].withdrawn.clone();
    let hole = Some("It has a hole".to_owned());
    let taken = site.accept(&make(0, 1, hole.as_deref(), &work, None));
    assert_eq!(why(taken.expect("taken")), hole);
    let quiet = make(0, 2, None, &work, None);
    assert_eq!(why(site.accept(&quiet).expect("taken")), hole, "left out");
    assert_eq!(why(site.read_again(&quiet).expect("reads")), hole);
    // What a stolen key called withdrawn goes with it.
    let recovery = charter(&reserve, 7, &[&new]);
    let clean = make(7, 1, None, &new, Some(&recovery));
    assert_eq!(why(site.accept(&clean).expect("recovered")), None);
}

#[test]
fn what_is_kept_survives_being_written_down() {
    let (work, reserve, new) = (key(), key(), key());
    let mut site = site(&work, &reserve);
    let recovery = charter(&reserve, 7, &[&new]);
    let file = list(7, 3, &[&new], Some(&recovery));
    site.accept(&file).expect("taken");
    let text = serde_json::to_string(site.kept()).expect("json");
    let kept: Kept = serde_json::from_str(&text).expect("reads");
    let mut again = Trust::new(anchors(&[&work], &[&reserve]), kept);
    again.read_again(&file).expect("the last list");
    let older = list(7, 2, &[&new], None);
    assert_eq!(refusal(&mut again, &older), Refusal::Older);
}

#[test]
fn something_signed_that_is_no_catalogue_is_not_remembered() {
    let (work, reserve) = (key(), key());
    let mut site = site(&work, &reserve);
    let mut file = list(0, 1, &[&work], None);
    file.catalogue = "{}".into();
    let signature = work.0.sign(&crate::catalogue::message(&file.catalogue));
    file.signatures[0].signature = hex::encode(signature.to_bytes());
    let why = refusal(&mut site, &file);
    assert!(matches!(why, Refusal::Unreadable { .. }), "{why}");
    assert!(site.kept().seen.is_none());
}

/// Review 53, BD9. What is kept lies in the database. Whoever writes there and has a stolen key takes
/// the reserve's word away and puts their own list and its numbers in place: read again it is
/// believed, though it names a charter that is not in force, which `accept` refuses.
#[test]
fn attack_a_kept_list_cannot_name_a_charter_that_is_not_kept() {
    let (work, reserve, new) = (key(), key(), key());
    let mut site = site(&work, &reserve);
    let recovery = charter(&reserve, 7, &[&new]);
    site.accept(&list(7, 1, &[&new], Some(&recovery)))
        .expect("recovered");
    let evil = named("evil", 7, u64::MAX, &[&work], None);
    let catalogue = Catalogue::parse(&evil.catalogue).expect("reads");
    let kept = Kept {
        charter: None,
        seen: Some(Seen::of(&catalogue, &evil.catalogue)),
        ..Kept::default()
    };
    let mut changed = Trust::new(anchors(&[&work], &[&reserve]), kept);
    assert!(changed.accept(&evil).is_err());
    assert!(changed.read_again(&evil).is_err());
}
