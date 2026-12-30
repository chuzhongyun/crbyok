//! Real Web grant, encrypted channel, synthetic Cursor file state, temporary disk.
pub mod web_remote;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};
use web_remote::{Browser, Harness};

async fn read(b: &mut Browser) -> Value {
    let data = b.socket.next().await.unwrap().unwrap().into_data();
    let plain = b.transport.read(&data).unwrap();
    assert_eq!(&plain[4..12], &[0, 0, 0, 0, 0, 0, 0, 1]);
    serde_json::from_slice(&plain[12..]).unwrap()
}
async fn call(b: &mut Browser, id: u32, method: &str, p: Value) -> Value {
    let mut msg = id.to_be_bytes().to_vec();
    msg.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    msg.extend(serde_json::to_vec(&json!({"id":id,"m":method,"p":p})).unwrap());
    b.send(&msg).await;
    loop {
        let reply = read(b).await;
        if reply["id"] == id {
            assert!(reply["e"].is_null(), "{reply}");
            return reply["r"].clone();
        }
    }
}

#[tokio::test]
async fn encrypted_review_rejects_changed_revision_preserves_empty_file_and_keeps_without_rewriting(
) {
    tokio::time::timeout(Duration::from_secs(25),async{
        let h=Harness::scenario(None,"files").await;
        let root=Path::new(&h.root);
        let (sk,_)=remote_web_crypto::generate_keypair().unwrap();
        let credentials=h.grant(&sk,false).await;
        let mut b=h.resume(&sk,&credentials).await;
        assert!(h.service.web_status().await.unwrap().binding.unwrap().grant.review);
        let state=call(&mut b,1,"state",json!({})).await;
        let epoch=&state["clients"][0]["epoch"];
        let mut view=call(&mut b,2,"open",json!({"session":"chat-0","serial":1,"epoch":epoch})).await;
        while view["hydrated"]!=true{
            let msg=read(&mut b).await;
            if msg["ev"]=="session"{view=msg["d"].clone()}
        }
        let rows=view["file_changes"].as_array().unwrap();
        let row=|path:&str|rows.iter().find(|v|v["path"]==path).unwrap();
        assert_eq!(row("empty.txt")["kind"],"modified");
        assert_eq!(row("added.txt")["kind"],"added");
        assert_eq!(row("external.txt")["restorable"],false);
        let request=|path:&str|json!({"session":"chat-0","serial":1,"epoch":epoch,"targets":[{"path":path,"revision":row(path)["revision"]}]});
        let external=root.join("external.txt");
        let stamp=fs::metadata(&external).unwrap().modified().unwrap();
        assert_eq!(call(&mut b,3,"undo",request("external.txt")).await["conflicts"],json!(["external.txt"]));
        assert_eq!(call(&mut b,4,"keep",request("external.txt")).await["applied"],json!(["external.txt"]));
        assert_eq!(fs::metadata(&external).unwrap().modified().unwrap(),stamp);
        assert_eq!(fs::read_to_string(&external).unwrap(),"updated");
        assert_eq!(call(&mut b,5,"undo",request("empty.txt")).await["applied"],json!(["empty.txt"]));
        assert!(fs::read(root.join("empty.txt")).unwrap().is_empty());
        let new=root.join("added.txt");
        fs::write(&new,"changed after preview").unwrap();
        assert_eq!(call(&mut b,6,"undo",request("added.txt")).await["conflicts"],json!(["added.txt"]));
        assert_eq!(fs::read_to_string(&new).unwrap(),"changed after preview");
        h.service.shutdown().await;
    }).await.expect("encrypted file review");
}
