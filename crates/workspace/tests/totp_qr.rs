//! TOTP QR codes: reading the otpauth:// URI from a picture of one, as TOTP setup does with a
//! pasted screenshot or a dropped file, and drawing an Entry's TOTP as one to scan onto a phone.

use std::io::Cursor;

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use keefast_workspace::{QrModules, TotpQrError, read_totp_qr, totp_qr};
use secrecy::ExposeSecret;

const URI: &str = "otpauth://totp/Example:ada@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example";

/// `modules` as a picture: `scale` pixels a module, on a white margin, as a site shows it.
fn picture(modules: &QrModules, scale: u32, format: ImageFormat) -> Vec<u8> {
    let margin = 4 * scale;
    let side = modules.size * scale + 2 * margin;
    let image = RgbaImage::from_fn(side + 37, side + 11, |x, y| {
        let inside = |p: u32| p >= margin && p < margin + modules.size * scale;
        if inside(x) && inside(y) && modules.is_dark((x - margin) / scale, (y - margin) / scale) {
            Rgba([20, 20, 30, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    });
    encode(DynamicImage::ImageRgba8(image), format)
}

fn encode(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
    let image = match format {
        ImageFormat::Jpeg => DynamicImage::ImageRgb8(image.into_rgb8()),
        _ => image,
    };
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

#[test]
fn a_screenshot_of_a_sites_qr_code_gives_its_otpauth_uri() {
    for format in [ImageFormat::Png, ImageFormat::Jpeg] {
        let read = read_totp_qr(&picture(&totp_qr(URI).unwrap(), 5, format)).unwrap();
        assert_eq!(read.expose_secret(), URI, "{format:?}");
    }
}

#[test]
fn a_qr_code_on_a_transparent_background_is_read_as_on_white() {
    let modules = totp_qr(URI).unwrap();
    let scale = 4;
    let margin = 4 * scale;
    let side = modules.size * scale + 2 * margin;
    let image = RgbaImage::from_fn(side, side, |x, y| {
        let inside = |p: u32| p >= margin && p < margin + modules.size * scale;
        if inside(x) && inside(y) && modules.is_dark((x - margin) / scale, (y - margin) / scale) {
            Rgba([0, 0, 0, 255])
        } else {
            Rgba([0, 0, 0, 0])
        }
    });
    let read = read_totp_qr(&encode(DynamicImage::ImageRgba8(image), ImageFormat::Png)).unwrap();

    assert_eq!(read.expose_secret(), URI);
}

#[test]
fn a_picture_without_a_qr_code_says_so() {
    let blank = RgbaImage::from_pixel(200, 120, Rgba([250, 250, 250, 255]));

    let read = read_totp_qr(&encode(DynamicImage::ImageRgba8(blank), ImageFormat::Png));

    assert_eq!(read.unwrap_err(), TotpQrError::NoCode);
}

#[test]
fn a_qr_code_that_isnt_a_totp_is_refused() {
    let link = picture(
        &totp_qr("https://example.com/welcome").unwrap(),
        4,
        ImageFormat::Png,
    );

    assert_eq!(read_totp_qr(&link).unwrap_err(), TotpQrError::NotTotp);
}

#[test]
fn an_authenticators_export_of_several_accounts_is_refused_saying_why() {
    let export = picture(
        &totp_qr("otpauth-migration://offline?data=CjEKCkhlbGxvId6tvu8SGA").unwrap(),
        4,
        ImageFormat::Png,
    );

    let error = read_totp_qr(&export).unwrap_err();

    assert_eq!(error, TotpQrError::Migration);
    assert!(error.to_string().contains("several accounts"), "{error}");
}

#[test]
fn bytes_that_arent_a_picture_are_refused() {
    assert_eq!(
        read_totp_qr(b"%PDF-1.7 not a picture").unwrap_err(),
        TotpQrError::NotAPicture
    );
}

#[test]
fn a_picture_too_large_to_be_a_screenshot_is_refused_before_it_is_decoded() {
    // A PNG header claiming 20000 by 20000 pixels: refused from its size alone.
    let huge = RgbaImage::from_pixel(1, 1, Rgba([255, 255, 255, 255]));
    let mut png = encode(DynamicImage::ImageRgba8(huge), ImageFormat::Png);
    png[16..20].copy_from_slice(&20_000u32.to_be_bytes());
    png[20..24].copy_from_slice(&20_000u32.to_be_bytes());
    // The header's checksum covers its type and data (bytes 12 to 29).
    let crc = crc32(&png[12..29]);
    png[29..33].copy_from_slice(&crc.to_be_bytes());

    assert_eq!(read_totp_qr(&png).unwrap_err(), TotpQrError::TooLarge);
}

#[test]
fn the_qr_code_drawn_for_a_totp_is_square_and_holds_its_uri() {
    let modules = totp_qr(URI).unwrap();

    assert_eq!(modules.dark.len(), (modules.size * modules.size) as usize);
    // The finder pattern's corner is dark, the module after its ring light.
    assert!(modules.is_dark(0, 0));
    assert!(!modules.is_dark(1, 1));
}

/// PNG's CRC-32, bit by bit: enough for one header.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn a_uri_too_long_for_a_qr_code_is_refused_not_drawn() {
    // An Entry's title is in its TOTP URI, twice, as long as the user made it.
    let title = "a".repeat(1500);
    let uri = format!("otpauth://totp/{title}:ada?secret=JBSWY3DPEHPK3PXP&issuer={title}");

    assert_eq!(totp_qr(&uri).unwrap_err(), TotpQrError::TooLongToDraw);
}
