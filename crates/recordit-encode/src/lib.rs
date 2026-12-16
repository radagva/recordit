//! Hardware-accelerated macOS MP4 recorder (VideoToolbox H.264 + AAC via AVAssetWriter).

use std::ffi::{CString, c_char, c_void};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod macos_ffi {
    use super::*;

    unsafe extern "C" {
        pub fn recordit_encoder_create(
            output_path: *const c_char,
            width: u32,
            height: u32,
            fps: u32,
            bitrate_bps: u32,
        ) -> *mut c_void;

        pub fn recordit_encoder_append_video_rgba(
            handle: *mut c_void,
            rgba_data: *const u8,
            width: u32,
            height: u32,
            pts_ns: u64,
        ) -> i32;

        pub fn recordit_encoder_append_audio_f32(
            handle: *mut c_void,
            interleaved_stereo: *const f32,
            frame_count: u32,
        ) -> i32;

        pub fn recordit_encoder_finish(handle: *mut c_void) -> i32;

        pub fn recordit_trim_mp4(
            src_path: *const c_char,
            dst_path: *const c_char,
            start_sec: f64,
            end_sec: f64,
        ) -> i32;
    }
}

/// Losslessly trims an MP4 clip to `[start_sec, end_sec]` via macOS `AVAssetExportSession` passthrough.
pub fn trim_mp4_lossless(
    src_path: &Path,
    dst_path: &Path,
    start_sec: f64,
    end_sec: f64,
) -> Result<PathBuf, String> {
    if end_sec <= start_sec + 0.05 {
        return Err("Trim range must be longer than 0.05 seconds.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let c_src = CString::new(src_path.to_str().ok_or("Invalid source path")?)
            .map_err(|_| "Invalid source path")?;
        let c_dst = CString::new(dst_path.to_str().ok_or("Invalid destination path")?)
            .map_err(|_| "Invalid destination path")?;
        let rc = unsafe {
            macos_ffi::recordit_trim_mp4(c_src.as_ptr(), c_dst.as_ptr(), start_sec, end_sec)
        };
        if rc == 1 {
            Ok(dst_path.to_path_buf())
        } else {
            Err(format!("Trim failed (code {rc})"))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (src_path, dst_path, start_sec, end_sec);
        Err("MP4 trimming is supported on macOS.".into())
    }
}

/// Lightweight 48 kHz 16-bit stereo PCM WAV stem writer for optional multi-track audio editing.
pub struct WavStemWriter {
    path: PathBuf,
    writer: BufWriter<File>,
    data_bytes: u32,
}

impl WavStemWriter {
    pub fn create(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let file = File::create(&path).map_err(|e| format!("Failed to create WAV stem: {e}"))?;
        let mut writer = BufWriter::new(file);
        // Write placeholder 44-byte WAV header (patched with final size on finish()).
        writer
            .write_all(&[0u8; 44])
            .map_err(|e| format!("Failed to write WAV header: {e}"))?;
        Ok(Self {
            path,
            writer,
            data_bytes: 0,
        })
    }

    pub fn append_stereo_f32(&mut self, samples: &[f32]) -> Result<(), String> {
        for &s in samples {
            let clamped = s.clamp(-1.0, 1.0);
            let i16_val = (clamped * 32767.0).round() as i16;
            self.writer
                .write_all(&i16_val.to_le_bytes())
                .map_err(|e| format!("WAV write error: {e}"))?;
            self.data_bytes = self.data_bytes.saturating_add(2);
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<PathBuf, String> {
        self.writer.flush().map_err(|e| e.to_string())?;
        let mut file = self.writer.into_inner().map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;

        let sample_rate: u32 = 48_000;
        let channels: u16 = 2;
        let bits: u16 = 16;
        let byte_rate: u32 = sample_rate * (channels as u32) * (bits as u32 / 8);
        let block_align: u16 = channels * (bits / 8);
        let riff_size: u32 = 36u32.saturating_add(self.data_bytes);

        let mut hdr = [0u8; 44];
        hdr[0..4].copy_from_slice(b"RIFF");
        hdr[4..8].copy_from_slice(&riff_size.to_le_bytes());
        hdr[8..12].copy_from_slice(b"WAVE");
        hdr[12..16].copy_from_slice(b"fmt ");
        hdr[16..20].copy_from_slice(&16u32.to_le_bytes());
        hdr[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
        hdr[22..24].copy_from_slice(&channels.to_le_bytes());
        hdr[24..28].copy_from_slice(&sample_rate.to_le_bytes());
        hdr[28..32].copy_from_slice(&byte_rate.to_le_bytes());
        hdr[32..34].copy_from_slice(&block_align.to_le_bytes());
        hdr[34..36].copy_from_slice(&bits.to_le_bytes());
        hdr[36..40].copy_from_slice(b"data");
        hdr[40..44].copy_from_slice(&self.data_bytes.to_le_bytes());
        file.write_all(&hdr).map_err(|e| e.to_string())?;
        Ok(self.path)
    }
}

/// Active MP4 hardware encoder writing H.264 video + 48 kHz stereo AAC audio.
pub struct Mp4Recorder {
    output_path: PathBuf,
    width: u32,
    height: u32,
    #[cfg(target_os = "macos")]
    handle: *mut c_void,
}

unsafe impl Send for Mp4Recorder {}

impl Mp4Recorder {
    pub fn start(
        output_path: impl AsRef<Path>,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, String> {
        let output_path = output_path.as_ref().to_path_buf();
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create output directory: {e}"))?;
        }
        let w = width & !1;
        let h = height & !1;
        let pixels = (w as u64) * (h as u64);
        let base_bitrate = if pixels > 2_500_000 {
            24_000_000
        } else if pixels > 500_000 {
            10_000_000
        } else {
            2_000_000
        };
        let bitrate_bps = if fps >= 60 {
            (base_bitrate as f32 * 1.4) as u32
        } else {
            base_bitrate
        };

        #[cfg(target_os = "macos")]
        {
            let path_str = output_path
                .to_str()
                .ok_or_else(|| "Output path is not valid UTF-8.".to_string())?;
            let c_path = CString::new(path_str).map_err(|_| "Invalid output path.".to_string())?;
            let handle = unsafe {
                macos_ffi::recordit_encoder_create(c_path.as_ptr(), w, h, fps, bitrate_bps)
            };
            if handle.is_null() {
                return Err("Failed to initialize macOS AVAssetWriter MP4 encoder.".into());
            }
            Ok(Self {
                output_path,
                width: w,
                height: h,
                handle,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (fps, bitrate_bps);
            Err("MP4 hardware encoding is supported on macOS.".into())
        }
    }

    pub fn output_path(&self) -> &Path {
        &self.output_path
    }

    pub fn append_video_rgba(&mut self, rgba: &[u8], pts_ns: u64) -> Result<(), String> {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if rgba.len() != expected {
            return Err(format!(
                "Frame size mismatch: got {} bytes, expected {expected}",
                rgba.len()
            ));
        }
        #[cfg(target_os = "macos")]
        {
            let rc = unsafe {
                macos_ffi::recordit_encoder_append_video_rgba(
                    self.handle,
                    rgba.as_ptr(),
                    self.width,
                    self.height,
                    pts_ns,
                )
            };
            if rc < 0 {
                return Err(format!("Failed to append video frame (code {rc})"));
            }
        }
        Ok(())
    }

    pub fn append_audio_stereo_f32(&mut self, interleaved_stereo: &[f32]) -> Result<(), String> {
        let frames = (interleaved_stereo.len() / 2) as u32;
        if frames == 0 {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let rc = unsafe {
                macos_ffi::recordit_encoder_append_audio_f32(
                    self.handle,
                    interleaved_stereo.as_ptr(),
                    frames,
                )
            };
            if rc < 0 {
                return Err(format!("Failed to append audio buffer (code {rc})"));
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<PathBuf, String> {
        #[cfg(target_os = "macos")]
        {
            if !self.handle.is_null() {
                let handle = self.handle;
                self.handle = std::ptr::null_mut();
                let rc = unsafe { macos_ffi::recordit_encoder_finish(handle) };
                if rc < 0 {
                    return Err(format!("Failed to finalize MP4 recording (code {rc})"));
                }
            }
        }
        Ok(self.output_path.clone())
    }
}

impl Drop for Mp4Recorder {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            let handle = self.handle;
            self.handle = std::ptr::null_mut();
            unsafe {
                macos_ffi::recordit_encoder_finish(handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_short_hardware_mp4_clip() {
        let path = PathBuf::from("/tmp/recordit_encoder_smoke_test.mp4");
        let _ = std::fs::remove_file(&path);
        let w = 320u32;
        let h = 180u32;
        let mut enc = Mp4Recorder::start(&path, w, h, 30).expect("start MP4 encoder");

        let mut frame = vec![0u8; (w * h * 4) as usize];
        let audio_chunk = vec![0.05f32; 1600 * 2]; // 33.3 ms @ 48 kHz stereo
        for i in 0..10u64 {
            let r = (i * 25) as u8;
            for px in frame.chunks_exact_mut(4) {
                px.copy_from_slice(&[r, 80, 190, 255]);
            }
            enc.append_video_rgba(&frame, i * 33_333_333)
                .expect("append video");
            enc.append_audio_stereo_f32(&audio_chunk)
                .expect("append audio");
        }

        let final_path = enc.finish().expect("finish MP4");
        let meta = std::fs::metadata(&final_path).expect("MP4 file exists");
        assert!(meta.len() > 1000, "MP4 should be non-empty, got {} bytes", meta.len());
        let _ = std::fs::remove_file(&final_path);
    }
}
