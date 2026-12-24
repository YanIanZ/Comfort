#![no_main]
use bytes::{Bytes, BytesMut};
use comfort_adapter_http::BoundedWsCodec;
use comfort_net::FrameCodec;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let codec = FrameCodec::new(4096);
    let mut stream_buf = BytesMut::from(data);
    let _ = codec.decode_stream(&mut stream_buf);
    let _ = codec.decode_datagram(Bytes::copy_from_slice(data));

    let ws = BoundedWsCodec::new_server(4096);
    let mut ws_buf = BytesMut::from(data);
    let _ = ws.decode_frame(&mut ws_buf);
});
