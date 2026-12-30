use remote_web_crypto::{
    browser_grant::{Attempt, Grant},
    device::{public, Device, Recovery, Role},
};
#[test]
fn approval_is_bound_to_one_machine_and_live_request() {
    let root = Recovery::create([1; 16], 1, &[2; 32]);
    let device = |n, role| Device {
        trust: root.trust(),
        role,
        id: [n; 16],
        noise: [n; 32],
        signing: public(&[n; 32]),
    };
    let desktop = device(3, Role::Desktop);
    let grant = Grant {
        desktop,
        browser: device(4, Role::Browser),
        id: [6; 16],
    };
    let proof = grant.sign(&[3; 32]).unwrap();
    assert!(grant.verify(&proof));
    assert!(!grant.browser.verify(&proof));
    assert!(grant.sign(&[4; 32]).is_none());
    assert!(!Grant {
        desktop: device(5, Role::Desktop),
        ..grant
    }
    .verify(&proof));
    assert!(!Grant {
        id: [7; 16],
        ..grant
    }
    .verify(&proof));
    let a = Attempt {
        grant,
        generation: 2,
        policy: 5,
        nonce: [7; 32],
        expires_ms: 4000,
    };
    let decision = a.decide(&[3; 32], true).unwrap();
    assert!(a.verify(true, &decision));
    assert!(!a.verify(false, &decision));
    assert!(!a.verify(true, &proof));
    assert!(!grant.verify(&decision));
    for other in [
        Attempt { generation: 3, ..a },
        Attempt {
            expires_ms: 4001,
            ..a
        },
        Attempt {
            nonce: [1; 32],
            ..a
        },
        Attempt { policy: 6, ..a },
    ] {
        assert!(!other.verify(true, &decision));
    }
    assert_eq!(a.code().len(), 6);
}
