use image::{ImageFormat, Rgb, RgbImage};

use super::*;

const KEY: u16 = 118;

fn decode(tile: &KeyImageJpeg) -> RgbImage {
    image::load_from_memory_with_format(tile.as_bytes(), ImageFormat::Jpeg)
        .expect("a rendered tile is a valid JPEG")
        .to_rgb8()
}

fn luma(pixel: Rgb<u8>) -> u16 {
    pixel.0.iter().copied().map(u16::from).sum::<u16>() / 3
}

#[test]
fn every_ring_icon_renders_to_a_key_sized_jpeg() {
    for icon in ActionRingIcon::ALL {
        let tile = render_tile(KeyFace::Icon(icon), KEY)
            .unwrap_or_else(|error| panic!("{icon:?}: {error}"));
        assert_eq!(decode(&tile).dimensions(), (118, 118), "{icon:?}");
    }
}

#[test]
fn a_blank_face_is_dark_everywhere() {
    let image = decode(&render_tile(KeyFace::Blank, KEY).unwrap());
    assert!(image.pixels().all(|pixel| luma(*pixel) < 16));
}

/// White glyph strokes in the middle, untouched black margins at the edges:
/// a `currentColor` left unresolved would draw black on black and fail the
/// first half, a mis-scaled glyph would bleed into the second.
#[test]
fn an_icon_is_drawn_bright_and_centred_inside_dark_margins() {
    let image = decode(&render_tile(KeyFace::Icon(ActionRingIcon::Copy), KEY).unwrap());
    let margin = u32::from(KEY) / 8;
    let (width, height) = image.dimensions();

    let bright_centre = image
        .enumerate_pixels()
        .filter(|(x, y, _)| {
            (margin..width - margin).contains(x) && (margin..height - margin).contains(y)
        })
        .filter(|(_, _, pixel)| luma(**pixel) > 200)
        .count();
    assert!(bright_centre > 100, "only {bright_centre} bright pixels");

    let edges_dark = image
        .enumerate_pixels()
        .filter(|(x, y, _)| {
            *x < margin || *y < margin || *x >= width - margin || *y >= height - margin
        })
        .all(|(_, _, pixel)| luma(*pixel) < 24);
    assert!(edges_dark, "glyph reaches into the margin");
}

#[test]
fn a_zero_sized_tile_is_refused() {
    assert!(matches!(
        render_tile(KeyFace::Blank, 0),
        Err(RenderError::TileSize(0))
    ));
}

mod custom_faces {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;

    /// Write `img` as a JPEG so a face renders from disk the way a real
    /// custom face does, and return its path.
    fn write_face(img: &RgbImage, name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "openlogi-face-test-{}-{}",
            std::process::id(),
            name
        ));
        img.save_with_format(&path, ImageFormat::Jpeg)
            .expect("a generated face saves");
        path
    }

    #[test]
    fn a_custom_face_fills_the_tile() {
        let img: RgbImage = RgbImage::from_pixel(56, 56, Rgb([200, 30, 30]));
        let path = write_face(&img, "square.jpg");
        let tile = render_tile(KeyFace::Image(Arc::new(path)), KEY).unwrap();
        let decoded = decode(&tile);
        // cover-crop + Lanczos of a flat colour keeps the colour across the
        // whole tile; JPEG ring near the edge only, so sample the middle
        assert!(luma(*decoded.get_pixel(59, 59)) > 60);
    }

    #[test]
    fn a_wide_face_is_center_cropped_not_stretched() {
        let img: RgbImage = RgbImage::from_pixel(300, 56, Rgb([30, 200, 30]));
        let path = write_face(&img, "wide.jpg");
        let tile = render_tile(KeyFace::Image(Arc::new(path)), KEY).unwrap();
        let decoded = decode(&tile);
        // both flanks come from inside the crop: green, not edge streaks
        assert!(luma(*decoded.get_pixel(20, 59)) > 60);
        assert!(luma(*decoded.get_pixel(97, 59)) > 60);
    }

    #[test]
    fn a_large_photo_still_renders() {
        // 512x512 of noise: the worst case for JPEG size — the write chunks
        // it into packets, so it must still come back a valid tile
        let mut img = RgbImage::new(512, 512);
        let mut seed = 0x12345678u32;
        for pixel in img.pixels_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *pixel = Rgb([seed as u8, (seed >> 8) as u8, (seed >> 16) as u8]);
        }
        let path = write_face(&img, "noise.jpg");
        let tile = render_tile(KeyFace::Image(Arc::new(path)), KEY).unwrap();
        assert!(tile.as_bytes().len() <= u16::MAX as usize);
    }

    #[test]
    fn a_missing_file_renders_as_an_error_the_watcher_blanks() {
        let path = std::env::temp_dir().join("openlogi-face-test-does-not-exist.jpg");
        let error = render_tile(KeyFace::Image(Arc::new(path)), KEY).unwrap_err();
        assert!(matches!(error, RenderError::LoadImage { .. }));
    }
}
