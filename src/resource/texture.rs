use anyhow::{Context, Result, bail, ensure};
use png::{BitDepth, ColorType, Decoder, Encoder, Transformations};
use std::io::Cursor;

#[derive(Clone, Default, Debug, Eq, PartialEq)]
pub struct Texture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

fn length(width: u32, height: u32) -> Result<usize> {
    let pixels = u64::from(width) * u64::from(height);
    let size = pixels.checked_mul(4).context("image dimensions overflow")?;
    Ok(usize::try_from(size)?)
}

impl Texture {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let size = length(width, height)?;
        ensure!(size <= 64 * 1024 * 1024, "texture exceeds 64 MiB");
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(size)?;
        pixels.resize(size, 0);
        Self::from_rgba(width, height, pixels)
    }

    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self> {
        ensure!(
            width == 0 && height == 0 || width != 0 && height != 0,
            "inconsistent image dimensions"
        );
        ensure!(
            length(width, height)? == pixels.len(),
            "expected one RGBA value per pixel"
        );
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn from_png(bytes: &[u8]) -> Result<Self> {
        let mut decoder = Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(Transformations::normalize_to_color8());
        let mut reader = decoder.read_info()?;
        let size = length(reader.info().width, reader.info().height)?;
        ensure!(size <= 64 * 1024 * 1024, "texture exceeds 64 MiB");
        let mut image = vec![
            0;
            reader
                .output_buffer_size()
                .context("PNG output size overflow")?
        ];
        let info = reader.next_frame(&mut image)?;
        image.truncate(info.buffer_size());
        let pixels = match info.color_type {
            ColorType::Rgba => image,
            ColorType::Rgb => image
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            ColorType::Grayscale => image.into_iter().flat_map(|n| [n, n, n, 255]).collect(),
            ColorType::GrayscaleAlpha => image
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            ColorType::Indexed => bail!("indexed PNG could not be expanded"),
        };
        Self::from_rgba(info.width, info.height, pixels)
    }

    pub fn png(&self) -> Result<Vec<u8>> {
        ensure!(!self.pixels.is_empty(), "cannot encode an empty texture");
        let mut bytes = Vec::new();
        let mut encoder = Encoder::new(&mut bytes, self.width, self.height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        writer.finish()?;
        Ok(bytes)
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    fn offset(&self, x: u32, y: u32) -> Option<usize> {
        (x < self.width && y < self.height)
            .then(|| (y as usize * self.width as usize + x as usize) * 4)
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let offset = self.offset(x, y)?;
        self.pixels[offset..offset + 4].try_into().ok()
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) -> Result<()> {
        let offset = self.offset(x, y).context("pixel out of bounds")?;
        self.pixels[offset..offset + 4].copy_from_slice(&rgba);
        Ok(())
    }
}
