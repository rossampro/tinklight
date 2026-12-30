use std::path::PathBuf;

/// Compute normalized RMS level (`0.0..=1.0`) for a slice of 16-bit signed PCM samples.
pub fn compute_pcm16_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let norm = (s as f64) / 32_768.0;
            norm * norm
        })
        .sum();
    ((sum_sq / (samples.len() as f64)).sqrt() as f32).clamp(0.0, 1.0)
}

/// Simple energy-based silence VAD operating on 100ms RMS chunks.
#[derive(Debug, Clone)]
pub struct SimpleVad {
    total_chunks: usize,
    speech_chunks: usize,
    silence_chunks: usize,
    heard_speech: bool,
    triggered: bool,
}

impl Default for SimpleVad {
    fn default() -> Self {
        Self::new()
    }
}

impl SimpleVad {
    pub const SPEECH_RMS_THRESHOLD: f32 = 0.018;
    pub const MIN_SPEECH_CHUNKS: usize = 3; // 300ms
    pub const SILENCE_TAIL_CHUNKS: usize = 12; // 1.2s
    pub const MAX_UTTERANCE_CHUNKS: usize = 450; // 45s

    pub fn new() -> Self {
        Self {
            total_chunks: 0,
            speech_chunks: 0,
            silence_chunks: 0,
            heard_speech: false,
            triggered: false,
        }
    }

    /// Push one ~100ms chunk RMS level. Returns `true` once when end-of-utterance is detected.
    pub fn push_chunk(&mut self, rms: f32) -> bool {
        if self.triggered {
            return true;
        }
        self.total_chunks += 1;
        if rms >= Self::SPEECH_RMS_THRESHOLD {
            self.speech_chunks += 1;
            self.silence_chunks = 0;
            if self.speech_chunks >= Self::MIN_SPEECH_CHUNKS {
                self.heard_speech = true;
            }
        } else {
            self.silence_chunks += 1;
        }
        if (self.heard_speech && self.silence_chunks >= Self::SILENCE_TAIL_CHUNKS)
            || self.total_chunks >= Self::MAX_UTTERANCE_CHUNKS
        {
            self.triggered = true;
        }
        self.triggered
    }
}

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
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};
    use std::sync::{Arc, OnceLock, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use super::{SimpleVad, compute_pcm16_rms, encode_wav_pcm16_mono, tts_temp_path};

    const SAMPLE_RATE: u32 = 16_000;
    const CHUNK_SAMPLES: usize = 1_600; // 100ms at 16kHz mono
    const MAX_RECORD_SAMPLES: usize = SAMPLE_RATE as usize * 600; // 10 min cap (~19 MB)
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

    fn query_mci(cmd: &str) -> Option<String> {
        let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = [0u16; 64];
        // SAFETY: wide is NUL-terminated UTF-16 and buf has space for 64 UTF-16 code units.
        let rc = unsafe {
            mciSendStringW(
                wide.as_ptr(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    type DoneCallback = Box<dyn FnOnce() + Send>;

    enum MciCmd {
        Play {
            bytes: Vec<u8>,
            ext: String,
            on_done: Option<DoneCallback>,
            reply: mpsc::Sender<Result<(), String>>,
        },
        Stop,
    }

    fn close_mci_alias() {
        let _ = send_mci("stop hermes_tts");
        let _ = send_mci("close hermes_tts");
    }

    fn mci_sender() -> &'static mpsc::Sender<MciCmd> {
        static SENDER: OnceLock<mpsc::Sender<MciCmd>> = OnceLock::new();
        SENDER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<MciCmd>();
            let _ = thread::Builder::new()
                .name("hermes-mci".to_string())
                .spawn(move || {
                    let mut active_done: Option<DoneCallback> = None;
                    loop {
                        let msg = if active_done.is_some() {
                            match rx.recv_timeout(Duration::from_millis(120)) {
                                Ok(cmd) => Some(cmd),
                                Err(mpsc::RecvTimeoutError::Timeout) => {
                                    let mode = query_mci("status hermes_tts mode")
                                        .unwrap_or_default()
                                        .trim()
                                        .to_ascii_lowercase();
                                    if mode != "playing" {
                                        close_mci_alias();
                                        if let Some(cb) = active_done.take() {
                                            cb();
                                        }
                                    }
                                    None
                                }
                                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            }
                        } else {
                            match rx.recv() {
                                Ok(cmd) => Some(cmd),
                                Err(_) => break,
                            }
                        };

                        let Some(cmd) = msg else { continue };
                        match cmd {
                            MciCmd::Stop => {
                                close_mci_alias();
                                if let Some(cb) = active_done.take() {
                                    cb();
                                }
                            }
                            MciCmd::Play {
                                bytes,
                                ext,
                                on_done,
                                reply,
                            } => {
                                close_mci_alias();
                                if let Some(cb) = active_done.take() {
                                    cb();
                                }
                                let result = (|| -> Result<(), String> {
                                    let path = tts_temp_path(&ext);
                                    if let Some(parent) = path.parent() {
                                        fs::create_dir_all(parent)
                                            .map_err(|e| format!("Could not create TTS dir: {e}"))?;
                                    }
                                    fs::write(&path, bytes)
                                        .map_err(|e| format!("Could not write TTS audio: {e}"))?;
                                    let open_cmd = format!(
                                        "open \"{}\" type mpegvideo alias hermes_tts",
                                        path.display()
                                    );
                                    let rc = send_mci(&open_cmd);
                                    if rc != 0 {
                                        return Err(format!("MCI open failed (code {rc})"));
                                    }
                                    let play_rc = send_mci("play hermes_tts");
                                    if play_rc != 0 {
                                        close_mci_alias();
                                        return Err(format!("MCI play failed (code {play_rc})"));
                                    }
                                    Ok(())
                                })();
                                if result.is_ok() {
                                    active_done = on_done;
                                } else if let Some(cb) = on_done {
                                    cb();
                                }
                                let _ = reply.send(result);
                            }
                        }
                    }
                    close_mci_alias();
                });
            tx
        })
    }

    pub struct NativeAudioRecorder {
        stop_flag: Arc<AtomicBool>,
        level_bits: Arc<AtomicU32>,
        vad_triggered: Arc<AtomicBool>,
        worker: Option<JoinHandle<Result<Vec<i16>, String>>>,
    }

    impl Drop for NativeAudioRecorder {
        fn drop(&mut self) {
            self.stop_flag.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    impl NativeAudioRecorder {
        pub fn start() -> Result<Self, String> {
            Self::start_inner(false)
        }

        pub fn start_with_vad() -> Result<Self, String> {
            Self::start_inner(true)
        }

        pub fn current_level(&self) -> f32 {
            f32::from_bits(self.level_bits.load(Ordering::Relaxed))
        }

        pub fn vad_triggered(&self) -> bool {
            self.vad_triggered.load(Ordering::Acquire)
        }

        fn start_inner(vad_enabled: bool) -> Result<Self, String> {
            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop_bg = stop_flag.clone();
            let level_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
            let level_bg = level_bits.clone();
            let vad_triggered = Arc::new(AtomicBool::new(false));
            let vad_bg = vad_triggered.clone();
            let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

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
                let rc = unsafe { waveInOpen(&mut hwi, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) };
                if rc != MMSYSERR_NOERROR || hwi.is_null() {
                    let msg = format!("Could not open microphone (waveInOpen error {rc})");
                    let _ = ready_tx.send(Err(msg.clone()));
                    return Err(msg);
                }

                let buf_bytes = CHUNK_SAMPLES * 2;
                let mut backing: Vec<Vec<u8>> =
                    (0..NUM_BUFFERS).map(|_| vec![0u8; buf_bytes]).collect();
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
                    // SAFETY: reset before unpreparing/closing so WinMM releases active buffers.
                    unsafe {
                        waveInReset(hwi);
                        for hdr in &mut headers {
                            waveInUnprepareHeader(hwi, hdr, hdr_size);
                        }
                        waveInClose(hwi);
                    }
                    let msg = format!("Could not start microphone (waveInStart error {start_rc})");
                    let _ = ready_tx.send(Err(msg.clone()));
                    return Err(msg);
                }
                let _ = ready_tx.send(Ok(()));

                let mut captured: Vec<i16> = Vec::with_capacity(SAMPLE_RATE as usize * 10);
                let mut vad = SimpleVad::new();
                while !stop_bg.load(Ordering::Acquire) && captured.len() < MAX_RECORD_SAMPLES {
                    let mut should_stop = false;
                    for (idx, hdr) in headers.iter_mut().enumerate() {
                        // SAFETY: WinMM driver thread mutates dw_flags and dw_bytes_recorded.
                        let flags = unsafe { std::ptr::read_volatile(&hdr.dw_flags) };
                        if (flags & WHDR_DONE) != 0 {
                            let recorded =
                                unsafe { std::ptr::read_volatile(&hdr.dw_bytes_recorded) } as usize;
                            fence(Ordering::Acquire);
                            let n_bytes = recorded.min(backing[idx].len());
                            let start_len = captured.len();
                            for pair in backing[idx][..n_bytes].as_chunks::<2>().0 {
                                if captured.len() >= MAX_RECORD_SAMPLES {
                                    break;
                                }
                                captured.push(i16::from_le_bytes(*pair));
                            }
                            if captured.len() > start_len {
                                let rms = compute_pcm16_rms(&captured[start_len..]);
                                level_bg.store(rms.to_bits(), Ordering::Relaxed);
                                if vad_enabled && vad.push_chunk(rms) {
                                    vad_bg.store(true, Ordering::Release);
                                    should_stop = true;
                                }
                            }
                            unsafe {
                                std::ptr::write_volatile(&mut hdr.dw_bytes_recorded, 0);
                                std::ptr::write_volatile(&mut hdr.dw_flags, flags & !WHDR_DONE);
                                waveInAddBuffer(hwi, hdr, hdr_size);
                            }
                            if should_stop {
                                break;
                            }
                        }
                    }
                    if should_stop {
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }

                // SAFETY: stop device before reading final buffers and unpreparing.
                unsafe { waveInReset(hwi) };
                for (idx, hdr) in headers.iter_mut().enumerate() {
                    let flags = unsafe { std::ptr::read_volatile(&hdr.dw_flags) };
                    let recorded =
                        unsafe { std::ptr::read_volatile(&hdr.dw_bytes_recorded) } as usize;
                    if (flags & WHDR_DONE) != 0 && recorded > 0 {
                        fence(Ordering::Acquire);
                        let n_bytes = recorded.min(backing[idx].len());
                        for pair in backing[idx][..n_bytes].as_chunks::<2>().0 {
                            if captured.len() >= MAX_RECORD_SAMPLES {
                                break;
                            }
                            captured.push(i16::from_le_bytes(*pair));
                        }
                    }
                    unsafe { waveInUnprepareHeader(hwi, hdr, hdr_size) };
                }
                unsafe { waveInClose(hwi) };
                Ok(captured)
            });

            match ready_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    stop_flag,
                    level_bits,
                    vad_triggered,
                    worker: Some(worker),
                }),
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

        pub fn stop_and_encode_wav(mut self) -> Result<Vec<u8>, String> {
            self.stop_flag.store(true, Ordering::Release);
            let worker = self
                .worker
                .take()
                .ok_or_else(|| "Microphone worker already stopped".to_string())?;
            let samples = worker
                .join()
                .map_err(|_| "Microphone thread panicked".to_string())??;
            Ok(encode_wav_pcm16_mono(&samples, SAMPLE_RATE))
        }
    }

    pub fn play_audio_bytes_with_done(
        bytes: Vec<u8>,
        ext: String,
        on_done: Option<DoneCallback>,
    ) -> Result<(), String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        mci_sender()
            .send(MciCmd::Play {
                bytes,
                ext,
                on_done,
                reply: reply_tx,
            })
            .map_err(|_| "Audio playback thread unavailable".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "Audio playback thread stopped".to_string())?
    }

    pub fn play_audio_bytes(bytes: &[u8], ext: &str) -> Result<(), String> {
        play_audio_bytes_with_done(bytes.to_vec(), ext.to_string(), None)
    }

    pub fn stop_audio_playback() {
        let _ = mci_sender().send(MciCmd::Stop);
    }

    #[cfg(test)]
    pub(super) const TEST_MAX_RECORD_SAMPLES: usize = MAX_RECORD_SAMPLES;
}

#[cfg(not(windows))]
mod win_impl {
    use std::fs;
    use std::io::Read;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Mutex, OnceLock};
    use std::thread;

    use super::{encode_wav_pcm16_mono, tts_temp_path};

    const SAMPLE_RATE: u32 = 16_000;

    fn active_player() -> &'static Mutex<Option<Child>> {
        static PLAYER: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
        PLAYER.get_or_init(|| Mutex::new(None))
    }

    pub struct NativeAudioRecorder {
        child: Child,
    }

    impl NativeAudioRecorder {
        pub fn start() -> Result<Self, String> {
            let candidates: &[(&str, &[&str])] = &[
                (
                    "parecord",
                    &["--format=s16le", "--rate=16000", "--channels=1"],
                ),
                (
                    "arecord",
                    &["-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "raw"],
                ),
            ];
            for (bin, args) in candidates {
                if let Ok(child) = Command::new(bin)
                    .args(*args)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    return Ok(Self { child });
                }
            }
            Err("No POSIX audio recorder found (install parecord or arecord)".to_string())
        }

        pub fn start_with_vad() -> Result<Self, String> {
            Self::start()
        }

        pub fn current_level(&self) -> f32 {
            0.0
        }

        pub fn vad_triggered(&self) -> bool {
            false
        }

        pub fn stop_and_encode_wav(mut self) -> Result<Vec<u8>, String> {
            let _ = self.child.kill();
            let mut raw = Vec::new();
            if let Some(mut stdout) = self.child.stdout.take() {
                let _ = stdout.read_to_end(&mut raw);
            }
            let _ = self.child.wait();
            let mut samples = Vec::with_capacity(raw.len() / 2);
            for &chunk in raw.as_chunks::<2>().0 {
                samples.push(i16::from_le_bytes(chunk));
            }
            Ok(encode_wav_pcm16_mono(&samples, SAMPLE_RATE))
        }
    }

    pub fn play_audio_bytes_with_done(
        bytes: Vec<u8>,
        ext: String,
        on_done: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), String> {
        stop_audio_playback();
        let path = tts_temp_path(&ext);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let path_str = path.display().to_string();
        let candidates: &[(&str, &[&str])] = &[
            ("paplay", &[path_str.as_str()]),
            ("aplay", &[path_str.as_str()]),
            (
                "ffplay",
                &["-nodisp", "-autoexit", "-loglevel", "quiet", path_str.as_str()],
            ),
        ];
        for (bin, args) in candidates {
            if let Ok(child) = Command::new(bin)
                .args(*args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Ok(mut guard) = active_player().lock() {
                    *guard = Some(child);
                }
                if let Some(cb) = on_done {
                    thread::spawn(move || {
                        loop {
                            let done = active_player()
                                .lock()
                                .ok()
                                .and_then(|mut g| {
                                    let child = g.as_mut()?;
                                    match child.try_wait() {
                                        Ok(Some(_)) | Err(_) => {
                                            *g = None;
                                            Some(true)
                                        }
                                        Ok(None) => Some(false),
                                    }
                                })
                                .unwrap_or(true);
                            if done {
                                break;
                            }
                            thread::sleep(std::time::Duration::from_millis(120));
                        }
                        cb();
                    });
                }
                return Ok(());
            }
        }
        if let Some(cb) = on_done {
            cb();
        }
        Err("No POSIX audio player found (install paplay, aplay, or ffplay)".to_string())
    }

    pub fn play_audio_bytes(bytes: &[u8], ext: &str) -> Result<(), String> {
        play_audio_bytes_with_done(bytes.to_vec(), ext.to_string(), None)
    }

    pub fn stop_audio_playback() {
        if let Ok(mut guard) = active_player().lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub use win_impl::{
    NativeAudioRecorder, play_audio_bytes, play_audio_bytes_with_done, stop_audio_playback,
};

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

    #[test]
    fn tts_temp_path_sanitizes_extension() {
        assert_eq!(
            tts_temp_path(".wav").file_name().and_then(|s| s.to_str()),
            Some("reply.wav")
        );
        assert_eq!(
            tts_temp_path("../bad!").file_name().and_then(|s| s.to_str()),
            Some("reply.bad")
        );
        assert_eq!(
            tts_temp_path("...").file_name().and_then(|s| s.to_str()),
            Some("reply.mp3")
        );
        #[cfg(windows)]
        assert_eq!(win_impl::TEST_MAX_RECORD_SAMPLES, 16_000 * 600);
    }

    #[test]
    fn compute_pcm16_rms_handles_silence_and_full_scale() {
        assert_eq!(compute_pcm16_rms(&[]), 0.0);
        assert_eq!(compute_pcm16_rms(&[0, 0, 0, 0]), 0.0);
        let full = compute_pcm16_rms(&[i16::MIN, i16::MIN]);
        assert!((full - 1.0).abs() < 1e-4, "expected ~1.0, got {full}");
        let mid = compute_pcm16_rms(&[16_384, -16_384]);
        assert!((mid - 0.5).abs() < 1e-3, "expected ~0.5, got {mid}");
    }

    #[test]
    fn simple_vad_ignores_silence_triggers_after_speech_and_caps_duration() {
        let mut vad = SimpleVad::new();
        for _ in 0..30 {
            assert!(!vad.push_chunk(0.002));
        }
        // Short blip below MIN_SPEECH_CHUNKS should not arm VAD.
        assert!(!vad.push_chunk(0.08));
        assert!(!vad.push_chunk(0.08));
        for _ in 0..20 {
            assert!(!vad.push_chunk(0.002));
        }
        // Sustained speech arms VAD, then SILENCE_TAIL_CHUNKS triggers end-of-utterance.
        for _ in 0..SimpleVad::MIN_SPEECH_CHUNKS {
            assert!(!vad.push_chunk(0.08));
        }
        for _ in 0..(SimpleVad::SILENCE_TAIL_CHUNKS - 1) {
            assert!(!vad.push_chunk(0.001));
        }
        assert!(vad.push_chunk(0.001));

        // Max utterance cap triggers even during continuous speech.
        let mut cap_vad = SimpleVad::new();
        for _ in 0..(SimpleVad::MAX_UTTERANCE_CHUNKS - 1) {
            assert!(!cap_vad.push_chunk(0.05));
        }
        assert!(cap_vad.push_chunk(0.05));
    }
}
