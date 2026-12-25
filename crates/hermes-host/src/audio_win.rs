use std::path::PathBuf;

/// Encode 16-bit signed mono PCM samples into a standard RIFF/WAVE byte buffer.
pub fn encode_wav_pcm16_mono(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() as u32).saturating_mul(2);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32.saturating_add(data_bytes)).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn tts_temp_path(ext: &str) -> PathBuf {
    let clean = ext
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>();
    let suffix = if clean.is_empty() { "mp3" } else { &clean };
    crate::paths::desktop_state_dir()
        .join("tmp-tts")
        .join(format!("reply.{suffix}"))
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use super::{encode_wav_pcm16_mono, tts_temp_path};

    const SAMPLE_RATE: u32 = 16_000;
    const CHUNK_SAMPLES: usize = 1_600; // 100ms at 16kHz mono
    const NUM_BUFFERS: usize = 4;
    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
    const CALLBACK_NULL: u32 = 0;
    const WHDR_DONE: u32 = 0x0000_0001;
    const MMSYSERR_NOERROR: u32 = 0;

    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    struct WaveHdr {
        lp_data: *mut u8,
        dw_buffer_length: u32,
        dw_bytes_recorded: u32,
        dw_user: usize,
        dw_flags: u32,
        dw_loops: u32,
        lp_next: *mut WaveHdr,
        reserved: usize,
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn waveInOpen(
            phwi: *mut *mut c_void,
            u_device_id: u32,
            pwfx: *const WaveFormatEx,
            dw_callback: usize,
            dw_instance: usize,
            fdw_open: u32,
        ) -> u32;
        fn waveInPrepareHeader(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveInUnprepareHeader(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveInAddBuffer(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveInStart(hwi: *mut c_void) -> u32;
        fn waveInReset(hwi: *mut c_void) -> u32;
        fn waveInClose(hwi: *mut c_void) -> u32;
        fn mciSendStringW(
            lpsz_command: *const u16,
            lpsz_return_string: *mut u16,
            cch_return: u32,
            hwnd_callback: *mut c_void,
        ) -> u32;
    }

    fn send_mci(cmd: &str) -> u32 {
        let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: wide is NUL-terminated UTF-16 and lives for the duration of the call.
        unsafe { mciSendStringW(wide.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut()) }
    }

    pub struct NativeAudioRecorder {
        stop_flag: Arc<AtomicBool>,
        worker: JoinHandle<Result<Vec<i16>, String>>,
    }

    impl NativeAudioRecorder {
        pub fn start() -> Result<Self, String> {
            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop_bg = stop_flag.clone();
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();

            let worker = thread::spawn(move || {
                let fmt = WaveFormatEx {
                    w_format_tag: WAVE_FORMAT_PCM,
                    n_channels: 1,
                    n_samples_per_sec: SAMPLE_RATE,
                    n_avg_bytes_per_sec: SAMPLE_RATE * 2,
                    n_block_align: 2,
                    w_bits_per_sample: 16,
                    cb_size: 0,
                };
                let mut hwi: *mut c_void = std::ptr::null_mut();
                // SAFETY: all pointers are valid and sized accurately for waveInOpen.
                let rc = unsafe {
                    waveInOpen(
                        &mut hwi,
                        WAVE_MAPPER,
                        &fmt,
                        0,
                        0,
                        CALLBACK_NULL,
                    )
                };
                if rc != MMSYSERR_NOERROR || hwi.is_null() {
                    let msg = format!("Could not open microphone (waveInOpen error {rc})");
                    let _ = ready_tx.send(Err(msg.clone()));
                    return Err(msg);
                }

                let buf_bytes = CHUNK_SAMPLES * 2;
                let mut backing: Vec<Vec<u8>> = (0..NUM_BUFFERS).map(|_| vec![0u8; buf_bytes]).collect();
                let mut headers: Vec<WaveHdr> = backing
                    .iter_mut()
                    .map(|b| WaveHdr {
                        lp_data: b.as_mut_ptr(),
                        dw_buffer_length: buf_bytes as u32,
                        dw_bytes_recorded: 0,
                        dw_user: 0,
                        dw_flags: 0,
                        dw_loops: 0,
                        lp_next: std::ptr::null_mut(),
                        reserved: 0,
                    })
                    .collect();
                let hdr_size = std::mem::size_of::<WaveHdr>() as u32;

                for hdr in &mut headers {
                    // SAFETY: backing buffer outlives prepared header until unprepare before return.
                    unsafe {
                        waveInPrepareHeader(hwi, hdr, hdr_size);
                        waveInAddBuffer(hwi, hdr, hdr_size);
                    }
                }
                // SAFETY: valid open handle with prepared buffers.
                let start_rc = unsafe { waveInStart(hwi) };
                if start_rc != MMSYSERR_NOERROR {
                    for hdr in &mut headers {
                        unsafe { waveInUnprepareHeader(hwi, hdr, hdr_size) };
                    }
                    unsafe { waveInClose(hwi) };
                    let msg = format!("Could not start microphone (waveInStart error {start_rc})");
                    let _ = ready_tx.send(Err(msg.clone()));
                    return Err(msg);
                }
                let _ = ready_tx.send(Ok(()));

                let mut captured: Vec<i16> = Vec::with_capacity(SAMPLE_RATE as usize * 10);
                while !stop_bg.load(Ordering::Acquire) {
                    for (idx, hdr) in headers.iter_mut().enumerate() {
                        if (hdr.dw_flags & WHDR_DONE) != 0 {
                            let n_bytes = (hdr.dw_bytes_recorded as usize).min(backing[idx].len());
                            for pair in backing[idx][..n_bytes].as_chunks::<2>().0 {
                                captured.push(i16::from_le_bytes(*pair));
                            }
                            hdr.dw_bytes_recorded = 0;
                            hdr.dw_flags &= !WHDR_DONE;
                            // SAFETY: buffer is still prepared and owned by this thread.
                            unsafe {
                                waveInAddBuffer(hwi, hdr, hdr_size);
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(20));
                }

                // SAFETY: stop device before reading final buffers and unpreparing.
                unsafe { waveInReset(hwi) };
                for (idx, hdr) in headers.iter_mut().enumerate() {
                    if (hdr.dw_flags & WHDR_DONE) != 0 && hdr.dw_bytes_recorded > 0 {
                        let n_bytes = (hdr.dw_bytes_recorded as usize).min(backing[idx].len());
                        for pair in backing[idx][..n_bytes].as_chunks::<2>().0 {
                            captured.push(i16::from_le_bytes(*pair));
                        }
                    }
                    unsafe { waveInUnprepareHeader(hwi, hdr, hdr_size) };
                }
                unsafe { waveInClose(hwi) };
                Ok(captured)
            });

            match ready_rx.recv() {
                Ok(Ok(())) => Ok(Self { stop_flag, worker }),
                Ok(Err(e)) => {
                    let _ = worker.join();
                    Err(e)
                }
                Err(_) => {
                    let _ = worker.join();
                    Err("Microphone thread failed to start".to_string())
                }
            }
        }

        pub fn stop_and_encode_wav(self) -> Result<Vec<u8>, String> {
            self.stop_flag.store(true, Ordering::Release);
            let samples = self
                .worker
                .join()
                .map_err(|_| "Microphone thread panicked".to_string())??;
            Ok(encode_wav_pcm16_mono(&samples, SAMPLE_RATE))
        }
    }

    pub fn play_audio_bytes(bytes: &[u8], ext: &str) -> Result<(), String> {
        stop_audio_playback();
        let path = tts_temp_path(ext);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Could not create TTS dir: {e}"))?;
        }
        fs::write(&path, bytes).map_err(|e| format!("Could not write TTS audio: {e}"))?;
        let open_cmd = format!("open \"{}\" type mpegvideo alias hermes_tts", path.display());
        let rc = send_mci(&open_cmd);
        if rc != 0 {
            return Err(format!("MCI open failed (code {rc})"));
        }
        let play_rc = send_mci("play hermes_tts");
        if play_rc != 0 {
            let _ = send_mci("close hermes_tts");
            return Err(format!("MCI play failed (code {play_rc})"));
        }
        Ok(())
    }

    pub fn stop_audio_playback() {
        let _ = send_mci("stop hermes_tts");
        let _ = send_mci("close hermes_tts");
    }
}

#[cfg(not(windows))]
mod win_impl {
    pub struct NativeAudioRecorder;

    impl NativeAudioRecorder {
        pub fn start() -> Result<Self, String> {
            Err("Native audio recording is only implemented on Windows".to_string())
        }

        pub fn stop_and_encode_wav(self) -> Result<Vec<u8>, String> {
            Err("Native audio recording is only implemented on Windows".to_string())
        }
    }

    pub fn play_audio_bytes(_bytes: &[u8], _ext: &str) -> Result<(), String> {
        Err("Native audio playback is only implemented on Windows".to_string())
    }

    pub fn stop_audio_playback() {}
}

pub use win_impl::{NativeAudioRecorder, play_audio_bytes, stop_audio_playback};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_wav_pcm16_mono_writes_valid_riff_header_and_payload() {
        let samples = [0i16, 1000, -1000, i16::MAX];
        let wav = encode_wav_pcm16_mono(&samples, 16_000);
        assert_eq!(wav.len(), 44 + samples.len() * 2);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        assert_eq!(i16::from_le_bytes(wav[46..48].try_into().unwrap()), 1000);
    }
}
