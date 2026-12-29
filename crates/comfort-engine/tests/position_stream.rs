//! Loopback transport fixture. The single-actor payload is test-only.
use comfort_core::{ComfortResult, WorldId};
use comfort_engine::{
    replication::{Change, PositionStream},
    ComfortEngine,
};
use comfort_net::{
    spawn_tcp_listener,
    transport::{Delivery, TransportHub},
    FramedTcpClient, SessionEnvelope, WireFrame,
};
use std::time::Duration;

async fn receive(hub: &TransportHub) -> SessionEnvelope {
    loop {
        if let Some(frame) = hub.poll_fair_inbound(1).pop() {
            return frame;
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn tcp_snapshot_and_delta_require_inbound_session_ack() {
    tokio::time::timeout(Duration::from_secs(5), roundtrip())
        .await
        .expect("loopback deadline")
        .unwrap();
}

async fn roundtrip() -> ComfortResult<()> {
    let mut engine = ComfortEngine::new(Default::default())?;
    engine.start()?;
    let hub = engine.transport().clone();
    let addr = spawn_tcp_listener(
        ([127, 0, 0, 1], 0).into(),
        hub.clone(),
        engine.shutdown_controller(),
    )
    .await?;
    let mut client = FramedTcpClient::connect(addr, 4096).await?;
    client.send(&WireFrame::new(1, "fixture")?).await?;
    let session = receive(&hub).await.session_id;
    assert_eq!(hub.delivery(session)?, Delivery::OrderedStream);
    let player = engine
        .state_mut()
        .spawn_player(session, WorldId::parse("ROOM")?, 4., 4.)?;
    // Authentication is supplied by the isolated fixture, never by a wire field.
    hub.with_table(|t| t.mark_authenticated(session, Some(player)))?;
    let mut stream = PositionStream::new(session, player, 1)?;
    for (index, x) in [4.0f32, 5.0].into_iter().enumerate() {
        engine.state_mut().teleport_player(player, x, 4.)?;
        let update = stream.stage(engine.state(), &[player])?.unwrap();
        assert_eq!(update.base, (index == 1).then_some(1));
        let [Change::Position(id, px, py)] = update.changes.as_slice() else {
            panic!("expected one actor")
        };
        let mut data = Vec::new();
        data.extend_from_slice(&update.sequence.to_be_bytes());
        data.extend_from_slice(&update.base.unwrap_or_default().to_be_bytes());
        data.extend_from_slice(&id.get().to_be_bytes());
        data.extend_from_slice(&px.to_be_bytes());
        data.extend_from_slice(&py.to_be_bytes());
        hub.send_to(session, WireFrame::new(2, data)?)?;
        let packet = client.recv_timeout(Duration::from_secs(2)).await?;
        assert_eq!(packet.channel, 2);
        assert_eq!(packet.payload.len(), 32);
        assert_eq!(packet.payload[8..16], (index as u64).to_be_bytes());
        assert_eq!(packet.payload[16..24], player.get().to_be_bytes());
        assert_eq!(packet.payload[24..28], x.to_be_bytes());
        assert_eq!(packet.payload[28..32], 4.0f32.to_be_bytes());
        client
            .send(&WireFrame::new(3, packet.payload.slice(..8))?)
            .await?;
        let ack = receive(&hub).await;
        assert_eq!(ack.frame.channel, 3);
        stream.acknowledge(
            ack.session_id,
            u64::from_be_bytes(ack.frame.payload.as_ref().try_into().unwrap()),
        )?;
        assert!(stream.stage(engine.state(), &[player])?.is_none());
    }
    engine.shutdown()?;
    while hub.metrics().active_sessions != 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(hub.queued_frame_bytes(), 0);
    Ok(())
}
