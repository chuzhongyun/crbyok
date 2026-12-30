use remote_web_crypto::{generate_keypair, Handshake};

#[test]
fn authenticated_noise_session_rejects_replay() {
    let (client_private, client_public) = generate_keypair().unwrap();
    let (server_private, server_public) = generate_keypair().unwrap();
    let mut client = Handshake::new(true, &client_private, b"test-route").unwrap();
    let mut server = Handshake::new(false, &server_private, b"test-route").unwrap();
    server.read(&client.write(&[]).unwrap()).unwrap();
    client.read(&server.write(&[]).unwrap()).unwrap();
    server.read(&client.write(&[]).unwrap()).unwrap();
    assert_eq!(client.peer().unwrap(), server_public);
    assert_eq!(server.peer().unwrap(), client_public);
    let mut client = client.finish(&server_public).unwrap();
    let mut server = server.finish(&client_public).unwrap();
    let ciphertext = client.write(b"unique test message").unwrap();
    assert_ne!(ciphertext, b"unique test message");
    assert_eq!(server.read(&ciphertext).unwrap(), b"unique test message");
    assert!(server.read(&ciphertext).is_err());
}

#[test]
fn wrong_expected_peer_is_rejected() {
    let (a, _) = generate_keypair().unwrap();
    let (b, _) = generate_keypair().unwrap();
    let mut a = Handshake::new(true, &a, b"route").unwrap();
    let mut b = Handshake::new(false, &b, b"route").unwrap();
    b.read(&a.write(&[]).unwrap()).unwrap();
    a.read(&b.write(&[]).unwrap()).unwrap();
    b.read(&a.write(&[]).unwrap()).unwrap();
    assert!(a.finish(&[0; 32]).is_err());
}

#[test]
fn route_mismatch_rejects_handshake() {
    let (a, _) = generate_keypair().unwrap();
    let (b, _) = generate_keypair().unwrap();
    let mut a = Handshake::new(true, &a, b"route-a").unwrap();
    let mut b = Handshake::new(false, &b, b"route-b").unwrap();
    b.read(&a.write(&[]).unwrap()).unwrap();
    assert!(a.read(&b.write(&[]).unwrap()).is_err());
}

#[test]
fn oversized_and_modified_ciphertexts_are_rejected() {
    let (a, ap) = generate_keypair().unwrap();
    let (b, bp) = generate_keypair().unwrap();
    let mut a = Handshake::new(true, &a, b"route").unwrap();
    let mut b = Handshake::new(false, &b, b"route").unwrap();
    b.read(&a.write(&[]).unwrap()).unwrap();
    a.read(&b.write(&[]).unwrap()).unwrap();
    b.read(&a.write(&[]).unwrap()).unwrap();
    let mut a = a.finish(&bp).unwrap();
    let mut b = b.finish(&ap).unwrap();
    assert!(a.write(&vec![1; 65_520]).is_err());
    let mut message = a.write(b"hello").unwrap();
    message[0] ^= 1;
    assert!(b.read(&message).is_err());
}

#[test]
fn ciphertext_from_an_old_session_is_not_valid_after_a_new_handshake() {
    fn connect(
        a: &[u8],
        b: &[u8],
        ap: &[u8],
        bp: &[u8],
    ) -> (remote_web_crypto::Transport, remote_web_crypto::Transport) {
        let mut first = Handshake::new(true, a, b"same-route").unwrap();
        let mut second = Handshake::new(false, b, b"same-route").unwrap();
        second.read(&first.write(&[]).unwrap()).unwrap();
        first.read(&second.write(&[]).unwrap()).unwrap();
        second.read(&first.write(&[]).unwrap()).unwrap();
        (first.finish(bp).unwrap(), second.finish(ap).unwrap())
    }
    let (a, ap) = generate_keypair().unwrap();
    let (b, bp) = generate_keypair().unwrap();
    let (mut old_sender, _) = connect(&a, &b, &ap, &bp);
    let old_ciphertext = old_sender.write(b"old connection").unwrap();
    let (_, mut new_receiver) = connect(&a, &b, &ap, &bp);
    assert!(new_receiver.read(&old_ciphertext).is_err());
}
