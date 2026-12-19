use super::*;

/// A counter, not randomness: enough to make every test reproducible.
fn counter() -> impl FnMut(&mut [u8]) {
    let mut n = 1u8;
    move |b: &mut [u8]| {
        for x in b.iter_mut() {
            *x = n;
            n = n.wrapping_mul(31).wrapping_add(7);
        }
    }
}

fn key(seed: u8) -> SecretKey {
    SecretKey::from_bytes([seed; 32])
}

#[test]
fn sealed_to_two_keys_opens_with_either() {
    let (a, b) = (key(1), key(2));
    let e = seal(
        "team-a",
        "gh",
        3,
        &[a.public(), b.public()],
        b"ghp_secret",
        &mut counter(),
    )
    .expect("seal");
    assert_eq!(e.open(&a).expect("open a"), b"ghp_secret");
    assert_eq!(e.open(&b).expect("open b"), b"ghp_secret");
    assert_eq!(e.open(&key(3)), Err(SealError::NotARecipient));
    let again = Envelope::parse(&e.to_json()).expect("parse");
    assert_eq!(again.open(&a).expect("open parsed"), b"ghp_secret");
}

#[test]
fn a_moved_or_altered_envelope_does_not_open() {
    let (a, b) = (key(1), key(2));
    let e = seal(
        "team-a",
        "gh",
        3,
        &[a.public(), b.public()],
        b"s3cret",
        &mut counter(),
    )
    .expect("seal");
    for change in [
        |e: &mut Envelope| e.team = "team-b".into(),
        |e: &mut Envelope| e.connection = "other".into(),
        |e: &mut Envelope| e.version = 4,
    ] {
        let mut moved = e.clone();
        change(&mut moved);
        assert_eq!(moved.open(&a), Err(SealError::Unopenable));
    }
    // Dropping a recipient changes the header, so the rest no longer open.
    let mut dropped = e.clone();
    dropped.recipients.retain(|r| r.key == a.public().id());
    assert_eq!(dropped.open(&a), Err(SealError::Unopenable));
    // A recipient's stanza moved under another key id is refused.
    let mut swapped = e.clone();
    swapped.recipients[0].wrapped = swapped.recipients[1].wrapped.clone();
    let opened = [swapped.open(&a), swapped.open(&b)];
    assert!(opened.contains(&Err(SealError::Unopenable)));
    let mut body = e.clone();
    let mut bytes = STANDARD.decode(&body.body).expect("b64");
    bytes[0] ^= 1;
    body.body = STANDARD.encode(bytes);
    assert_eq!(body.open(&a), Err(SealError::Unopenable));
}

#[test]
fn bounds() {
    let a = key(1).public();
    let mut fill = counter();
    assert_eq!(
        seal("t", "c", 1, &[a], b"", &mut fill),
        Err(SealError::BadSecret)
    );
    assert_eq!(
        seal("t", "c", 1, &[a], b"  \n", &mut fill),
        Err(SealError::BadSecret)
    );
    let big = vec![b'x'; MAX_SECRET_BYTES + 1];
    assert_eq!(
        seal("t", "c", 1, &[a], &big, &mut fill),
        Err(SealError::BadSecret)
    );
    assert_eq!(
        seal("t", "c", 1, &[], b"x", &mut fill),
        Err(SealError::BadRecipients)
    );
    assert_eq!(
        seal("t", "c", 1, &[a, a], b"x", &mut fill),
        Err(SealError::BadRecipients)
    );
    assert!(matches!(
        seal("t", "c", 0, &[a], b"x", &mut fill),
        Err(SealError::BadEnvelope(_))
    ));
    // A low-order public key gives no shared secret.
    let zero = PublicKey::from_bytes([0; 32]);
    assert_eq!(
        seal("t", "c", 1, &[zero], b"x", &mut fill),
        Err(SealError::BadKey)
    );
    assert!(Envelope::parse("{}").is_err());
    assert!(Envelope::parse(&"x".repeat(MAX_ENVELOPE_BYTES + 1)).is_err());
}

#[test]
fn key_lines() {
    let k = key(9);
    let p = k.public();
    assert_eq!(PublicKey::parse(&p.line()), Ok(p));
    assert_eq!(PublicKey::parse(&p.to_base64()), Ok(p));
    assert!(p.id().starts_with('k') && p.id().len() == 17);
    assert_eq!(p.fingerprint().split(' ').count(), 8);
    let other = key(8).public();
    let forged = format!("{KEY_LINE_PREFIX} {} {}", other.id(), p.to_base64());
    assert_eq!(PublicKey::parse(&forged), Err(SealError::KeyIdMismatch));
    assert_eq!(PublicKey::parse("nope"), Err(SealError::BadKey));
    let round = SecretKey::from_base64(&k.to_base64()).expect("secret b64");
    assert_eq!(round.public(), p);
}
