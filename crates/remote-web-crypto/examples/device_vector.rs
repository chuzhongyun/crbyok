//! Deterministic public test fixture. No production keys or data.
use remote_web_crypto::device::{public, Device, Recovery, Role};
fn main() {
    let kit = Recovery::create([1; 16], 1, &[2; 32]);
    let desktop = Device {
        trust: kit.trust(),
        role: Role::Desktop,
        id: [3; 16],
        noise: [4; 32],
        signing: public(&[5; 32]),
    };
    println!("{}", hex::encode(kit.export().as_slice()));
    println!("{}", hex::encode(kit.sign(&desktop).unwrap()));
}
