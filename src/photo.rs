//! 올릴 사진을 다듬는다. 새로 만든 파일을 올리므로 촬영 위치 같은 정보는 남지 않는다.
use std::io::{BufReader, Cursor};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{
    DynamicImage, GenericImageView as _, ImageDecoder as _, ImageError, ImageFormat, ImageReader,
};

/// GitHub는 500px을 권장한다. 고해상도 화면에서도 선명하게 두 배로 올린다
const SIDE: u32 = 1024;

/// 사진을 읽어 똑바로 세우고, 짧은 쪽이 `SIDE`를 넘지 않게 줄인다
pub fn open(path: &Path) -> Result<DynamicImage, String> {
    let file =
        std::fs::File::open(path).map_err(|error| format!("파일을 읽지 못했습니다. ({error})"))?;
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format();
    let reader = reader.map_err(|error| format!("파일을 읽지 못했습니다. ({error})"))?;
    use ImageFormat::{Bmp, Jpeg, Png, WebP};
    if !matches!(reader.format(), Some(Jpeg | Png | WebP | Bmp)) {
        return Err("JPEG, PNG, WebP, BMP 사진만 올릴 수 있습니다.".into());
    }
    let mut decoder = reader.into_decoder().map_err(reason)?;
    let orientation = decoder.orientation().map_err(reason)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(reason)?;
    image.apply_orientation(orientation);
    let (width, height) = image.dimensions();
    let short = width.min(height);
    if short > SIDE {
        let scaled = |side: u32| (u64::from(side) * u64::from(SIDE) / u64::from(short)) as u32;
        image = image.resize_exact(scaled(width), scaled(height), FilterType::CatmullRom);
    }
    Ok(image)
}

/// 정사각형으로 자른다. `position`은 긴 쪽에서의 위치다 (0은 왼쪽이나 위, 1은 오른쪽이나 아래)
pub fn crop(image: &DynamicImage, position: f32) -> DynamicImage {
    let (width, height) = image.dimensions();
    let side = width.min(height);
    let start = |length: u32| ((length - side) as f32 * position).round() as u32;
    image.crop_imm(start(width), start(height), side, side)
}

/// 올릴 파일과 그 종류. 투명한 곳이 있으면 PNG, 없으면 JPEG다
pub fn encode(image: &DynamicImage) -> Result<(Vec<u8>, &'static str), String> {
    let mut file = Vec::new();
    if image.color().has_alpha() && image.to_rgba8().pixels().any(|pixel| pixel[3] < 255) {
        let image = DynamicImage::from(image.to_rgba8());
        image
            .write_to(&mut Cursor::new(&mut file), ImageFormat::Png)
            .map_err(reason)?;
        return Ok((file, "image/png"));
    }
    JpegEncoder::new_with_quality(&mut file, 90)
        .encode_image(&image.to_rgb8())
        .map_err(reason)?;
    Ok((file, "image/jpeg"))
}

fn reason(error: ImageError) -> String {
    match error {
        ImageError::Limits(_) => "사진이 너무 큽니다.".into(),
        ImageError::Unsupported(_) => "이 앱이 읽지 못하는 종류의 사진입니다.".into(),
        error => format!("사진이 깨져 있습니다. ({error})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    const RED: [u8; 3] = [200, 0, 0];
    const GREEN: [u8; 3] = [0, 200, 0];
    const BLUE: [u8; 3] = [0, 0, 200];

    /// 긴 쪽을 셋으로 나눠 빨강, 초록, 파랑으로 칠한 사진
    fn stripes(width: u32, height: u32) -> DynamicImage {
        RgbImage::from_fn(width, height, |x, y| {
            Rgb([RED, GREEN, BLUE][(x.max(y) * 3 / width.max(height)) as usize])
        })
        .into()
    }

    fn saved(name: &str, bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    fn bytes(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn crop_takes_a_square_along_the_longer_side() {
        for (width, height) in [(300, 100), (100, 300)] {
            let image = stripes(width, height);
            for (position, color) in [(0.0, RED), (0.5, GREEN), (1.0, BLUE)] {
                let square = crop(&image, position);
                assert_eq!(square.dimensions(), (100, 100));
                let colors = square.to_rgb8();
                assert!(
                    colors.pixels().all(|pixel| pixel.0 == color),
                    "{width}x{height} {position}"
                );
            }
        }
        assert_eq!(crop(&stripes(90, 90), 0.5).dimensions(), (90, 90));
    }

    #[test]
    fn a_sideways_phone_photo_is_turned_upright() {
        // 위는 희고 아래는 검은 사진에 "오른쪽으로 90도 돌려서 보라"(방향 6)는 정보를 넣는다
        let stored = RgbImage::from_fn(60, 40, |_, y| Rgb([if y < 20 { 255 } else { 0 }; 3]));
        let mut jpeg = bytes(&stored.into(), ImageFormat::Jpeg);
        let exif = b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        let (_dir, path) = saved("phone.jpg", &jpeg);
        let image = open(&path).unwrap();
        assert_eq!(image.dimensions(), (40, 60));
        let image = image.to_rgb8();
        assert!(image.get_pixel(35, 30)[0] > 200 && image.get_pixel(5, 30)[0] < 50);
        // 올릴 파일에는 촬영 정보가 없다
        let (upload, _) = encode(&open(&path).unwrap()).unwrap();
        assert!(!upload.windows(4).any(|window| window == b"Exif"));
    }

    #[test]
    fn a_large_photo_is_reduced_to_1024() {
        let (_dir, path) = saved("large.png", &bytes(&stripes(3000, 2000), ImageFormat::Png));
        let image = open(&path).unwrap();
        assert_eq!(image.dimensions(), (1536, 1024));
        assert_eq!(crop(&image, 0.5).dimensions(), (1024, 1024));
        let (_dir, path) = saved("small.png", &bytes(&stripes(300, 200), ImageFormat::Png));
        assert_eq!(open(&path).unwrap().dimensions(), (300, 200)); // 작은 사진을 늘리지 않는다
    }

    #[test]
    fn only_transparent_photos_stay_png() {
        let mut image = RgbaImage::from_pixel(50, 50, Rgba([9, 9, 9, 255]));
        let (_, mime) = encode(&image.clone().into()).unwrap();
        assert_eq!(mime, "image/jpeg");
        image.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        let (file, mime) = encode(&image.into()).unwrap();
        assert_eq!(mime, "image/png");
        let again = image::load_from_memory(&file).unwrap().to_rgba8();
        assert_eq!(again.get_pixel(0, 0)[3], 0);
    }

    #[test]
    fn a_file_that_cannot_be_used_says_why() {
        let problem = |name: &str, bytes: &[u8]| {
            let (_dir, path) = saved(name, bytes);
            open(&path).unwrap_err()
        };
        assert!(problem("memo.jpg", b"hello").contains("JPEG, PNG"));
        let gif = b"GIF89a\x01\0\x01\0\0\0\0;";
        assert!(problem("moving.gif", gif).contains("JPEG, PNG"));
        let png = bytes(&stripes(300, 200), ImageFormat::Png);
        assert!(problem("cut.png", &png[..png.len() / 2]).contains("깨져"));
        assert!(
            open(Path::new("없는 파일.png"))
                .unwrap_err()
                .contains("읽지 못했습니다")
        );
    }
}
