//! TOTP QR codes: reading the `otpauth://` URI out of a picture of one (a screenshot pasted or a
//! file dropped during TOTP setup), and drawing an Entry's TOTP as a QR code to scan onto a phone.
//!
//! Both happen here, on this machine, in memory: the picture is decoded from the bytes given and
//! dropped once read, nothing is written to disk, and nothing reaches the network (ADR 0004,
//! update "TOTP QR codes"). Decoding is `rqrr`'s, drawing `qrcodegen`'s: small, pure Rust, with
//! no I/O of their own.

use image::{ImageReader, Limits};
use qrcodegen::{QrCode, QrCodeEcc};
use secrecy::SecretString;
use zeroize::Zeroizing;

/// The widest and tallest picture read: a screenshot of a whole 8K screen fits, a decompression
/// bomb doesn't.
const MAX_SIDE: u32 = 8192;

/// Why no TOTP could be read from a picture.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TotpQrError {
    #[error("That isn't a picture keefast can read: use a PNG, JPEG, GIF, BMP or WebP.")]
    NotAPicture,
    #[error("That picture is too large to read a QR code from.")]
    TooLarge,
    #[error("No QR code was found in that picture. Try a sharper or larger one.")]
    NoCode,
    #[error(
        "That QR code moves several accounts at once (an authenticator's export). Use the QR code the site shows for this account."
    )]
    Migration,
    #[error("That QR code isn't a TOTP code: it doesn't hold an otpauth:// URI.")]
    NotTotp,
    #[error(
        "This TOTP's URI is too long for a QR code. Shorten the Entry's title or username, or copy the URI instead."
    )]
    TooLongToDraw,
}

/// The `otpauth://` URI held by the first TOTP QR code in a picture (PNG, JPEG, GIF, BMP or
/// WebP), for the setup form to check like one pasted.
pub fn read_totp_qr(picture: &[u8]) -> Result<SecretString, TotpQrError> {
    let mut reader = ImageReader::new(std::io::Cursor::new(picture))
        .with_guessed_format()
        .map_err(|_| TotpQrError::NotAPicture)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|error| match error {
        image::ImageError::Limits(_) => TotpQrError::TooLarge,
        _ => TotpQrError::NotAPicture,
    })?;
    let (width, height) = (decoded.width(), decoded.height());
    // Greyscale, and on white: a transparent screenshot's see-through parts would read as black.
    let rgba = decoded.into_rgba8();
    let luma = |x: usize, y: usize| {
        let [r, g, b, a] = rgba.get_pixel(x as u32, y as u32).0;
        let grey = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000;
        (grey * u32::from(a) / 255 + (255 - u32::from(a))) as u8
    };
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(width as usize, height as usize, luma);
    let mut found_other = None;
    for grid in prepared.detect_grids() {
        let Ok((_, text)) = grid.decode() else {
            continue;
        };
        let text = Zeroizing::new(text);
        let lower = text.trim().to_ascii_lowercase();
        if lower.starts_with("otpauth://") {
            return Ok(SecretString::from(text.trim().to_owned()));
        }
        found_other = Some(if lower.starts_with("otpauth-migration://") {
            TotpQrError::Migration
        } else {
            TotpQrError::NotTotp
        });
    }
    Err(found_other.unwrap_or(TotpQrError::NoCode))
}

/// A QR code's dark modules, row by row from the top left, `size` by `size`, without the quiet
/// zone around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrModules {
    pub size: u32,
    pub dark: Vec<bool>,
}

impl QrModules {
    /// Whether the module at column `x`, row `y` is dark.
    pub fn is_dark(&self, x: u32, y: u32) -> bool {
        self.dark[(y * self.size + x) as usize]
    }
}

/// `uri` drawn as a QR code, at medium error correction as authenticator apps' own codes are. A
/// URI past a QR code's capacity is refused: the Entry's title and username are in it, as long as
/// the user made them.
pub fn totp_qr(uri: &str) -> Result<QrModules, TotpQrError> {
    let code =
        QrCode::encode_text(uri, QrCodeEcc::Medium).map_err(|_| TotpQrError::TooLongToDraw)?;
    let size = code.size();
    let dark = (0..size)
        .flat_map(|y| (0..size).map(move |x| (x, y)))
        .map(|(x, y)| code.get_module(x, y))
        .collect();
    Ok(QrModules {
        size: size as u32,
        dark,
    })
}
