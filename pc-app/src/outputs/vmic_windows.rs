use crate::outputs::VirtualMic;
use anyhow::{bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, SupportedStreamConfig};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const INPUT_SAMPLE_RATE: u32 = 48_000;
const MAX_RING_SAMPLES: usize = 48_000 / 8; // ~125 ms max buffer to keep latency low

fn is_virtual_cable_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("cable input")
        || lower.contains("vb-audio")
        || lower.contains("voicemeeter input")
        || lower.contains("virtual audio cable")
}

fn find_virtual_cable_device() -> Option<(cpal::Device, String)> {
    let host = cpal::default_host();
    let devices = host.output_devices().ok()?;
    for dev in devices {
        if let Ok(name) = dev.name() {
            if is_virtual_cable_name(&name) {
                return Some((dev, name));
            }
        }
    }
    None
}

/// Comprueba si hay un cable de audio virtual (VB-Cable / VoiceMeeter) instalado en Windows.
pub fn ensure_camcraft_virtual_mic() -> Result<bool> {
    Ok(find_virtual_cable_device().is_some())
}

pub struct WindowsWasapiVirtualMic {
    _stream: Stream,
    ring: Arc<Mutex<VecDeque<f32>>>,
    active: bool,
}

// `cpal::Stream` en Windows WASAPI se mantiene vivo dentro del backend thread
unsafe impl Send for WindowsWasapiVirtualMic {}

impl WindowsWasapiVirtualMic {
    pub fn try_start() -> Result<Self> {
        let Some((device, _name)) = find_virtual_cable_device() else {
            bail!("No se encontró VB-Cable / Virtual Audio Cable en dispositivos de salida WASAPI.");
        };

        let config: SupportedStreamConfig = device
            .default_output_config()
            .context("No se pudo obtener la configuración WASAPI del dispositivo virtual")?;

        let channels = config.channels() as usize;
        let out_rate = config.sample_rate().0;
        let ring: Arc<Mutex<VecDeque<f32>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(MAX_RING_SAMPLES)));
        let ring_cb = Arc::clone(&ring);

        let err_fn = |_err| {};

        let stream = match config.sample_format() {
            SampleFormat::F32 => device.build_output_stream(
                &config.into(),
                move |data: &mut [f32], _| {
                    fill_output_buffer_f32(data, channels, out_rate, &ring_cb);
                },
                err_fn,
                None,
            )?,
            SampleFormat::I16 => device.build_output_stream(
                &config.into(),
                move |data: &mut [i16], _| {
                    fill_output_buffer_i16(data, channels, out_rate, &ring_cb);
                },
                err_fn,
                None,
            )?,
            SampleFormat::U16 => device.build_output_stream(
                &config.into(),
                move |data: &mut [u16], _| {
                    fill_output_buffer_u16(data, channels, out_rate, &ring_cb);
                },
                err_fn,
                None,
            )?,
            other => bail!("Formato de muestra WASAPI no soportado: {other:?}"),
        };

        stream.play().context("Error iniciando stream WASAPI")?;

        Ok(Self {
            _stream: stream,
            ring,
            active: true,
        })
    }
}

fn pop_resampled_mono(ring: &mut VecDeque<f32>, out_rate: u32, step_acc: &mut f64) -> f32 {
    if out_rate == INPUT_SAMPLE_RATE {
        return ring.pop_front().unwrap_or(0.0);
    }
    let ratio = (INPUT_SAMPLE_RATE as f64) / (out_rate.max(1) as f64);
    let sample = ring.front().copied().unwrap_or(0.0);
    *step_acc += ratio;
    while *step_acc >= 1.0 {
        let _ = ring.pop_front();
        *step_acc -= 1.0;
    }
    sample
}

fn fill_output_buffer_f32(
    data: &mut [f32],
    channels: usize,
    out_rate: u32,
    ring: &Arc<Mutex<VecDeque<f32>>>,
) {
    let Ok(mut guard) = ring.lock() else {
        data.fill(0.0);
        return;
    };
    let mut acc = 0.0f64;
    for frame in data.chunks_mut(channels.max(1)) {
        let s = pop_resampled_mono(&mut guard, out_rate, &mut acc);
        for ch in frame.iter_mut() {
            *ch = s;
        }
    }
}

fn fill_output_buffer_i16(
    data: &mut [i16],
    channels: usize,
    out_rate: u32,
    ring: &Arc<Mutex<VecDeque<f32>>>,
) {
    let Ok(mut guard) = ring.lock() else {
        data.fill(0);
        return;
    };
    let mut acc = 0.0f64;
    for frame in data.chunks_mut(channels.max(1)) {
        let s = (pop_resampled_mono(&mut guard, out_rate, &mut acc).clamp(-1.0, 1.0) * 32767.0)
            as i16;
        for ch in frame.iter_mut() {
            *ch = s;
        }
    }
}

fn fill_output_buffer_u16(
    data: &mut [u16],
    channels: usize,
    out_rate: u32,
    ring: &Arc<Mutex<VecDeque<f32>>>,
) {
    let Ok(mut guard) = ring.lock() else {
        data.fill(32768);
        return;
    };
    let mut acc = 0.0f64;
    for frame in data.chunks_mut(channels.max(1)) {
        let s = ((pop_resampled_mono(&mut guard, out_rate, &mut acc).clamp(-1.0, 1.0) + 1.0)
            * 32767.5) as u16;
        for ch in frame.iter_mut() {
            *ch = s;
        }
    }
}

impl VirtualMic for WindowsWasapiVirtualMic {
    fn is_active(&self) -> bool {
        self.active
    }

    fn write_pcm_s16le_48k_mono(&mut self, pcm: &[u8]) -> Result<()> {
        let Ok(mut guard) = self.ring.lock() else {
            return Ok(());
        };
        for chunk in pcm.chunks_exact(2) {
            let sample_i16 = i16::from_le_bytes([chunk[0], chunk[1]]);
            guard.push_back((sample_i16 as f32) / 32768.0);
        }
        while guard.len() > MAX_RING_SAMPLES {
            guard.pop_front();
        }
        Ok(())
    }
}

pub fn try_start_virtual_mic() -> Result<Box<dyn VirtualMic>> {
    Ok(Box::new(WindowsWasapiVirtualMic::try_start()?))
}
