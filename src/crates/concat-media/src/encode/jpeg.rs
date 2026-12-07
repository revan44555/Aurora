// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! JPEG encoding for posters and thumbnails.

use std::path::Path;

use concat_core::frame::Frame;
use ffmpeg_the_third as ffmpeg;
use ffmpeg_the_third::codec::encoder;
use ffmpeg_the_third::format::Pixel;
use ffmpeg_the_third::software::scaling;
use ffmpeg_the_third::util::frame::video::Video;

use crate::error::{Error, Result};
use crate::ffi;

/// Encodes one frame as a JPEG, for posters and thumbnails written to disk.
///
/// `quality` is the JPEG quantiser scale, 2 (best) to 31 (worst) - the
/// `-q:v` of the command line.
pub fn jpeg(frame: &Frame, quality: u8) -> Result<Vec<u8>> {
    ffi::init();
    let path = Path::new("<jpeg>");
    let codec = encoder::find_by_name("mjpeg").ok_or_else(|| Error::Missing {
        what: "encoder",
        name: "mjpeg".to_owned(),
    })?;
    let mut video = ffmpeg::codec::Context::new_with_codec(codec)
        .encoder()
        .video()
        .map_err(|error| ffi::fail("jpeg encoder", path, error))?;
    video.set_width(frame.width());
    video.set_height(frame.height());
    video.set_format(Pixel::YUVJ420P);
    video.set_time_base(ffmpeg::Rational::new(1, 25));
    let quality = i32::from(quality.clamp(2, 31));
    video.set_qmin(quality);
    video.set_qmax(quality);
    let mut encoder = video
        .open()
        .map_err(|error| ffi::fail("open jpeg encoder", path, error))?;

    let mut rgba = Video::new(Pixel::RGBA, frame.width(), frame.height());
    {
        let stride = rgba.stride(0);
        let row = frame.width() as usize * 4;
        let data = rgba.data_mut(0);
        for (y, source) in frame.pixels().chunks_exact(row).enumerate() {
            data[y * stride..y * stride + row].copy_from_slice(source);
        }
    }
    let mut scaler = scaling::Context::get(
        Pixel::RGBA,
        frame.width(),
        frame.height(),
        Pixel::YUVJ420P,
        frame.width(),
        frame.height(),
        scaling::Flags::BILINEAR,
    )
    .map_err(|error| ffi::fail("scaler", path, error))?;
    let mut converted = Video::empty();
    scaler
        .run(&rgba, &mut converted)
        .map_err(|error| ffi::fail("convert", path, error))?;
    converted.set_pts(Some(0));

    encoder
        .send_frame(&converted)
        .map_err(|error| ffi::fail("encode", path, error))?;
    encoder
        .send_eof()
        .map_err(|error| ffi::fail("encode", path, error))?;
    let mut bytes = Vec::new();
    loop {
        let mut packet = ffmpeg::Packet::empty();
        match encoder.receive_packet(&mut packet) {
            Ok(()) => bytes.extend_from_slice(packet.data().unwrap_or(&[])),
            Err(ffmpeg::Error::Eof) => break,
            Err(error) if ffi::is_again(&error) => break,
            Err(error) => return Err(ffi::fail("encode", path, error)),
        }
    }
    Ok(bytes)
}
