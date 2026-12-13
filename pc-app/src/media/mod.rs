use anyhow::{Context, Result};
use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

/// Frame de video crudo en formato YUV420 planar compacto (I420),
/// listo para transformarse (rotación/espejo) y convertirse a RGBA (GPU egui) y YUYV422 (v4l2loopback).
#[derive(Debug, Clone)]
pub struct RawYuv420Frame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl RawYuv420Frame {
    pub fn expected_byte_len(width: usize, height: usize) -> usize {
        width * height + 2 * ((width / 2) * (height / 2))
    }

    pub fn from_openh264_yuv<T: YUVSource>(yuv: &T) -> Self {
        let (width, height) = yuv.dimensions();
        // Asegurar dimensiones pares para submuestreo 4:2:0 / 4:2:2
        let w = width & !1;
        let h = height & !1;
        let (y_stride, u_stride, v_stride) = yuv.strides();
        let y_src = yuv.y();
        let u_src = yuv.u();
        let v_src = yuv.v();

        let mut data = vec![0u8; Self::expected_byte_len(w, h)];
        let (y_dst, uv_dst) = data.split_at_mut(w * h);
        let uv_w = w / 2;
        let uv_h = h / 2;
        let (u_dst, v_dst) = uv_dst.split_at_mut(uv_w * uv_h);

        for r in 0..h {
            let src_off = r * y_stride;
            let dst_off = r * w;
            y_dst[dst_off..dst_off + w].copy_from_slice(&y_src[src_off..src_off + w]);
        }
        for r in 0..uv_h {
            let u_off = r * u_stride;
            let v_off = r * v_stride;
            let dst_off = r * uv_w;
            u_dst[dst_off..dst_off + uv_w].copy_from_slice(&u_src[u_off..u_off + uv_w]);
            v_dst[dst_off..dst_off + uv_w].copy_from_slice(&v_src[v_off..v_off + uv_w]);
        }

        Self {
            width: w,
            height: h,
            data,
        }
    }

    #[inline]
    fn map_coords(
        out_r: usize,
        out_c: usize,
        src_w: usize,
        src_h: usize,
        out_w: usize,
        out_h: usize,
        rotation_deg: u16,
        mirror_h: bool,
        mirror_v: bool,
    ) -> (usize, usize) {
        let c = if mirror_h { out_w - 1 - out_c } else { out_c };
        let r = if mirror_v { out_h - 1 - out_r } else { out_r };

        match rotation_deg % 360 {
            90 => (src_h - 1 - c, r),
            180 => (src_h - 1 - r, src_w - 1 - c),
            270 => (c, src_w - 1 - r),
            _ => (r, c),
        }
    }

    pub fn transformed_dimensions(&self, rotation_deg: u16) -> (usize, usize) {
        match rotation_deg % 360 {
            90 | 270 => (self.height, self.width),
            _ => (self.width, self.height),
        }
    }

    /// Convierte I420 (YUV420p) a RGBA8 aplicando rotación y espejo para subir a textura GPU de egui.
    pub fn to_rgba(&self, rotation_deg: u16, mirror_h: bool, mirror_v: bool) -> (usize, usize, Vec<u8>) {
        let src_w = self.width;
        let src_h = self.height;
        let (out_w, out_h) = self.transformed_dimensions(rotation_deg);

        let y_plane = &self.data[0..src_w * src_h];
        let uv_stride = src_w / 2;
        let u_offset = src_w * src_h;
        let v_offset = u_offset + uv_stride * (src_h / 2);
        let u_plane = &self.data[u_offset..v_offset];
        let v_plane = &self.data[v_offset..];

        let mut rgba = vec![0u8; out_w * out_h * 4];

        // Ruta rápida sin rotación ni espejo (el caso más común)
        if (rotation_deg % 360 == 0) && !mirror_h && !mirror_v {
            for row in 0..src_h {
                let y_row = row * src_w;
                let uv_row = (row / 2) * uv_stride;
                let dst_row = row * src_w * 4;
                for col in 0..src_w {
                    let y = y_plane[y_row + col] as i32;
                    let uv_idx = uv_row + (col / 2);
                    let u = u_plane[uv_idx] as i32 - 128;
                    let v = v_plane[uv_idx] as i32 - 128;

                    let c = (y - 16).max(0);
                    let dst_idx = dst_row + col * 4;
                    rgba[dst_idx] = ((298 * c + 409 * v + 128) >> 8).clamp(0, 255) as u8;
                    rgba[dst_idx + 1] =
                        ((298 * c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
                    rgba[dst_idx + 2] = ((298 * c + 516 * u + 128) >> 8).clamp(0, 255) as u8;
                    rgba[dst_idx + 3] = 255;
                }
            }
            return (out_w, out_h, rgba);
        }

        for row in 0..out_h {
            for col in 0..out_w {
                let (src_row, src_col) = Self::map_coords(
                    row,
                    col,
                    src_w,
                    src_h,
                    out_w,
                    out_h,
                    rotation_deg,
                    mirror_h,
                    mirror_v,
                );
                let y = y_plane[src_row * src_w + src_col] as i32;
                let uv_idx = (src_row / 2) * uv_stride + (src_col / 2);
                let u = u_plane[uv_idx] as i32 - 128;
                let v = v_plane[uv_idx] as i32 - 128;

                let c = (y - 16).max(0);
                let dst_idx = (row * out_w + col) * 4;
                rgba[dst_idx] = ((298 * c + 409 * v + 128) >> 8).clamp(0, 255) as u8;
                rgba[dst_idx + 1] = ((298 * c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
                rgba[dst_idx + 2] = ((298 * c + 516 * u + 128) >> 8).clamp(0, 255) as u8;
                rgba[dst_idx + 3] = 255;
            }
        }
        (out_w, out_h, rgba)
    }

    /// Convierte I420 (YUV420p) a YUYV 4:2:2 empaquetado para escribir directamente en v4l2loopback.
    pub fn to_yuyv(&self, rotation_deg: u16, mirror_h: bool, mirror_v: bool) -> (usize, usize, Vec<u8>) {
        let src_w = self.width;
        let src_h = self.height;
        let (out_w, out_h) = self.transformed_dimensions(rotation_deg);

        let y_plane = &self.data[0..src_w * src_h];
        let uv_stride = src_w / 2;
        let u_offset = src_w * src_h;
        let v_offset = u_offset + uv_stride * (src_h / 2);
        let u_plane = &self.data[u_offset..v_offset];
        let v_plane = &self.data[v_offset..];

        let mut yuyv = vec![0u8; out_w * out_h * 2];
        for row in 0..out_h {
            for pair in 0..(out_w / 2) {
                let col0 = pair * 2;
                let col1 = col0 + 1;
                let (sr0, sc0) = Self::map_coords(
                    row,
                    col0,
                    src_w,
                    src_h,
                    out_w,
                    out_h,
                    rotation_deg,
                    mirror_h,
                    mirror_v,
                );
                let (sr1, sc1) = Self::map_coords(
                    row,
                    col1,
                    src_w,
                    src_h,
                    out_w,
                    out_h,
                    rotation_deg,
                    mirror_h,
                    mirror_v,
                );
                let y0 = y_plane[sr0 * src_w + sc0];
                let y1 = y_plane[sr1 * src_w + sc1];
                let uv_idx = (sr0 / 2) * uv_stride + (sc0 / 2);
                let u = u_plane[uv_idx];
                let v = v_plane[uv_idx];

                let dst = (row * out_w + col0) * 2;
                yuyv[dst] = y0;
                yuyv[dst + 1] = u;
                yuyv[dst + 2] = y1;
                yuyv[dst + 3] = v;
            }
        }
        (out_w, out_h, yuyv)
    }

    /// Genera un patrón de barras de prueba animado para verificar la vista previa GPU
    /// y la salida hacia v4l2loopback incluso sin teléfono conectado.
    pub fn generate_test_pattern(width: usize, height: usize, tick: u64) -> Self {
        let mut data = vec![0u8; Self::expected_byte_len(width, height)];
        let (y_plane, uv_planes) = data.split_at_mut(width * height);
        let uv_len = (width / 2) * (height / 2);
        let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);

        let bars: [(u8, u8, u8); 7] = [
            (235, 128, 128), // Blanco
            (210, 16, 146),  // Amarillo
            (170, 166, 16),  // Cian
            (145, 54, 34),   // Verde
            (106, 202, 222), // Magenta
            (81, 90, 240),   // Rojo
            (41, 240, 110),  // Azul
        ];

        let moving_bar_x = ((tick as usize) * 6) % width;

        for r in 0..height {
            for c in 0..width {
                let bar_idx = (c * bars.len()) / width;
                let mut y_val = bars[bar_idx].0;
                if c.abs_diff(moving_bar_x) < 6 {
                    y_val = 255;
                }
                y_plane[r * width + c] = y_val;
            }
        }

        let uv_w = width / 2;
        let uv_h = height / 2;
        for r in 0..uv_h {
            for c in 0..uv_w {
                let bar_idx = (c * 2 * bars.len()) / width;
                u_plane[r * uv_w + c] = bars[bar_idx].1;
                v_plane[r * uv_w + c] = bars[bar_idx].2;
            }
        }

        Self {
            width,
            height,
            data,
        }
    }
}

/// Decodificador H.264 Annex-B nativo en memoria basado en Cisco OpenH264.
/// Decodifica cada paquete NAL de inmediato (0 frames de buffer, sin subprocesos ni pipes).
pub struct NativeH264Decoder {
    decoder: Decoder,
}

impl NativeH264Decoder {
    pub fn new() -> Result<Self> {
        let decoder = Decoder::new().context("No se pudo inicializar el decodificador nativo OpenH264")?;
        Ok(Self { decoder })
    }

    /// Decodifica un payload Annex-B (que puede contener uno o varios NALs como SPS+PPS+IDR)
    /// y devuelve el frame YUV420 resultante en el mismo instante en que se completa una imagen.
    pub fn decode_packet(&mut self, annex_b: &[u8]) -> Result<Option<RawYuv420Frame>> {
        let mut latest_frame = None;
        for nal in openh264::nal_units(annex_b) {
            if let Some(yuv) = self.decoder.decode(nal)? {
                latest_frame = Some(RawYuv420Frame::from_openh264_yuv(&yuv));
            }
        }
        Ok(latest_frame)
    }
}

/// Procesa muestras PCM s16le aplicando ganancia local, mute y calculando el pico para el vúmetro.
pub fn process_pcm_s16le(payload: &[u8], gain: f32, muted: bool, out_buf: &mut Vec<u8>) -> f32 {
    out_buf.clear();
    out_buf.reserve(payload.len());

    if muted {
        out_buf.resize(payload.len(), 0);
        return 0.0;
    }

    let mut max_abs: f32 = 0.0;
    for chunk in payload.chunks_exact(2) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
        let amplified = ((sample as f32) * gain).clamp(i16::MIN as f32, i16::MAX as f32);
        let norm = (amplified.abs()) / (i16::MAX as f32);
        if norm > max_abs {
            max_abs = norm;
        }
        out_buf.extend_from_slice(&(amplified as i16).to_le_bytes());
    }
    max_abs
}

#[cfg(test)]
mod tests {
    use super::*;
    use openh264::encoder::Encoder;
    use openh264::formats::YUVBuffer;

    #[test]
    fn decodes_continuous_h264_stream_immediately_frame_by_frame() {
        let mut encoder = Encoder::new().expect("Encoder OpenH264");
        let mut decoder = NativeH264Decoder::new().expect("Decoder OpenH264");

        let mut decoded_frames = 0;
        for i in 0..10u64 {
            let raw = RawYuv420Frame::generate_test_pattern(320, 240, i * 4);
            let yuv_buf = YUVBuffer::from_vec(raw.data, 320, 240);
            let bitstream = encoder.encode(&yuv_buf).expect("Encode frame");
            let bytes = bitstream.to_vec();

            if let Some(frame) = decoder.decode_packet(&bytes).expect("Decode packet") {
                assert_eq!(frame.width, 320);
                assert_eq!(frame.height, 240);
                decoded_frames += 1;
            }
        }
        assert_eq!(decoded_frames, 10, "Cada uno de los 10 frames debe decodificarse al instante");
    }
}
