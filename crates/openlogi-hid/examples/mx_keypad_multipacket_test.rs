//! One-off hardware test: does the keypad accept a MULTI-packet image write?
//! The verified probe painted ~1 KiB single-packet tiles; agent-painted
//! photo faces are 3–6 KiB (2+ packets) and time out. This paints key 1
//! with a noisy 118x118 JPEG that cannot fit one 4095-byte packet, with a
//! concurrent read loop polling the same handle DURING the writes (mimicking
//! the agent's read loop), and reports whether the 0x13 acks arrive.

use std::error::Error;
use std::io::Cursor;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use async_hid::{AsyncHidRead as _, AsyncHidWrite as _, HidBackend};
use futures_lite::StreamExt as _;
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder as _};

const KEY_VID: u16 = 0x046d;
const KEY_PID: u16 = 0xc354;
const PACKET_LEN: usize = 4095;

static BACKEND: OnceLock<HidBackend> = OnceLock::new();

async fn open_keypad() -> Result<(async_hid::DeviceReader, async_hid::DeviceWriter), Box<dyn Error>>
{
    let backend = BACKEND.get_or_init(HidBackend::default);
    let mut stream = backend
        .enumerate()
        .await
        .map_err(|e| format!("enumerate: {e}"))?;
    while let Some(d) = stream.next().await {
        if d.vendor_id == KEY_VID
            && d.product_id == KEY_PID
            && d.usage_page == 0xff43
            && d.usage_id == 0x1a02
        {
            return Ok(d.open().await.map_err(|e| format!("open: {e}"))?);
        }
    }
    Err("keypad ff43:1a02 node not found".into())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let (mut reader, mut writer) = open_keypad().await?;

    // noisy 118x118 JPEG — worst case for size
    let mut img = image::RgbImage::new(118, 118);
    let mut seed = 0xdeadbeefu32;
    for pixel in img.pixels_mut() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        *pixel = image::Rgb([seed as u8, (seed >> 8) as u8, (seed >> 16) as u8]);
    }
    let mut jpeg = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut jpeg, 90)
        .write_image(img.as_raw(), 118, 118, ExtendedColorType::Rgb8)?;
    let jpeg = jpeg.into_inner();
    let first_len = jpeg.len().min(PACKET_LEN - 20);
    let count = 1 + (jpeg.len() - first_len).div_ceil(PACKET_LEN - 5);
    println!("jpeg size: {} bytes -> {} packet(s)", jpeg.len(), count);

    let part = |index: u8| {
        index | 0x20 | if index == 1 { 0x80 } else { 0 }
            | if usize::from(index) == count { 0x40 } else { 0 }
    };

    let mut packets = Vec::new();
    let mut first = vec![0u8; PACKET_LEN];
    first[..4].copy_from_slice(&[0x14, 0xff, 0x02, 0x2b]);
    first[4] = part(1);
    first[5..7].copy_from_slice(&0x0100u16.to_be_bytes());
    first[7..9].copy_from_slice(&0x0100u16.to_be_bytes());
    first[9..11].copy_from_slice(&23u16.to_be_bytes());
    first[11..13].copy_from_slice(&6u16.to_be_bytes());
    first[13..15].copy_from_slice(&118u16.to_be_bytes());
    first[15..17].copy_from_slice(&118u16.to_be_bytes());
    first[17] = 0;
    first[18..20].copy_from_slice(&(jpeg.len() as u16).to_be_bytes());
    first[20..20 + first_len].copy_from_slice(&jpeg[..first_len]);
    packets.push(first);
    for (index, chunk) in (2u8..).zip(jpeg[first_len..].chunks(PACKET_LEN - 5)) {
        let mut packet = vec![0u8; PACKET_LEN];
        packet[..4].copy_from_slice(&[0x14, 0xff, 0x02, 0x2b]);
        packet[4] = part(index);
        packet[5..5 + chunk.len()].copy_from_slice(chunk);
        packets.push(packet);
    }

    // the agent-alike: a read loop polling DURING the writes
    let read_handle = tokio::spawn(async move {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut buf = [0u8; 64];
        while Instant::now() < deadline {
            let Ok(read) = tokio::time::timeout(
                Duration::from_millis(200),
                reader.read_input_report(&mut buf),
            )
            .await
            else {
                continue;
            };
            let Ok(n) = read else { break };
            let bytes = &buf[..n];
            if n >= 5 && bytes[0] == 0x13 && bytes[2] == 0x02 {
                println!("ACK: {:02x?}", &bytes[..10.min(n)]);
            }
        }
    });

    let start = Instant::now();
    for (i, packet) in packets.iter().enumerate() {
        writer.write_output_report(packet).await?;
        println!(
            "{:.2}s wrote packet {} ({} B)",
            start.elapsed().as_secs_f32(),
            i + 1,
            packet.len()
        );
    }

    tokio::time::sleep(Duration::from_secs(6)).await;
    read_handle.abort();
    println!("done — did the panel show static/noise on key 1 (top-left)?");
    Ok(())
}
