use std::ffi::c_void;
use std::io::Read;
use std::ptr::NonNull;

const LIMIT: usize = 8 * 1024 * 1024;

unsafe extern "C" {
    fn micro_android_decoder_create(
        sps: *const u8,
        sps_size: usize,
        pps: *const u8,
        pps_size: usize,
    ) -> *mut c_void;
    fn micro_android_decoder_free(decoder: *mut c_void);
    fn micro_android_buffer_free(buffer: *mut c_void);
    fn micro_android_decoder_frame(
        decoder: *mut c_void,
        bytes: *const u8,
        size: usize,
        png: *mut *mut u8,
        png_size: *mut usize,
    ) -> i32;
}

struct Decoder(NonNull<c_void>);

// The output loop owns the decoder and invokes it synchronously, with one frame in flight.
unsafe impl Send for Decoder {}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { micro_android_decoder_free(self.0.as_ptr()) };
    }
}

impl Decoder {
    fn new(sps: &[u8], pps: &[u8]) -> Result<Self, String> {
        let decoder = unsafe {
            micro_android_decoder_create(sps.as_ptr(), sps.len(), pps.as_ptr(), pps.len())
        };
        NonNull::new(decoder)
            .map(Self)
            .ok_or_else(|| "VideoToolbox could not open Android H.264".into())
    }

    fn decode(&mut self, sample: &[u8]) -> Result<Vec<u8>, String> {
        let mut data = std::ptr::null_mut();
        let mut length = 0;
        let status = unsafe {
            micro_android_decoder_frame(
                self.0.as_ptr(),
                sample.as_ptr(),
                sample.len(),
                &mut data,
                &mut length,
            )
        };
        if status != 0 || data.is_null() || length == 0 {
            return Err(format!(
                "VideoToolbox could not decode Android H.264 ({status})"
            ));
        }
        let bytes = unsafe { std::slice::from_raw_parts(data, length).to_vec() };
        unsafe { micro_android_buffer_free(data.cast()) };
        Ok(bytes)
    }
}

pub(super) struct Reader<R> {
    input: AnnexB<R>,
    pending: Option<Vec<u8>>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    decoder: Option<Decoder>,
}

impl<R: Read> Reader<R> {
    pub(super) fn new(input: R) -> Self {
        Self {
            input: AnnexB {
                reader: input,
                bytes: Vec::new(),
                ended: false,
            },
            pending: None,
            sps: None,
            pps: None,
            decoder: None,
        }
    }

    pub(super) fn input_mut(&mut self) -> &mut R {
        &mut self.input.reader
    }

    pub(super) fn next(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut sample = Vec::new();
        let mut has_slice = false;
        while let Some(nal) = self
            .pending
            .take()
            .map(|nal| Ok(Some(nal)))
            .unwrap_or_else(|| self.input.nal())?
        {
            let Some(first) = nal.first() else { continue };
            let kind = first & 0x1f;
            let slice = matches!(kind, 1..=5);
            // first_mb_in_slice is unsigned Exp-Golomb. The value 0 is the one-bit code '1'.
            if has_slice
                && (matches!(kind, 6..=9 | 14..=18)
                    || (slice && nal.get(1).is_some_and(|byte| byte & 0x80 != 0)))
            {
                self.pending = Some(nal);
                break;
            }
            match kind {
                7 if self.sps.as_ref() != Some(&nal) => {
                    self.sps = Some(nal);
                    self.decoder = None;
                }
                8 if self.pps.as_ref() != Some(&nal) => {
                    self.pps = Some(nal);
                    self.decoder = None;
                }
                1..=5 => {
                    if sample.len() + nal.len() + 4 > LIMIT {
                        return Err("Android H.264 frame exceeds the size limit".into());
                    }
                    sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    sample.extend_from_slice(&nal);
                    has_slice = true;
                }
                _ => {}
            }
        }
        if !has_slice {
            return Ok(None);
        }
        if self.decoder.is_none() {
            let sps = self
                .sps
                .as_deref()
                .ok_or("Android H.264 did not include a sequence description")?;
            let pps = self
                .pps
                .as_deref()
                .ok_or("Android H.264 did not include a picture description")?;
            self.decoder = Some(Decoder::new(sps, pps)?);
        }
        self.decoder
            .as_mut()
            .expect("decoder is initialized")
            .decode(&sample)
            .map(Some)
    }
}

struct AnnexB<R> {
    reader: R,
    bytes: Vec<u8>,
    ended: bool,
}

impl<R: Read> AnnexB<R> {
    fn nal(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut searched = 0;
        loop {
            let first = start_code(&self.bytes, 0);
            if let Some((_, start)) = first
                && let Some((end, _)) = start_code(&self.bytes, searched.max(start))
            {
                let nal = self.bytes[start..end].to_vec();
                self.bytes.drain(..end);
                return Ok(Some(nal));
            }
            if self.ended {
                let buffer = std::mem::take(&mut self.bytes);
                return Ok(first.map(|(_, start)| buffer[start..].to_vec()));
            }
            if self.bytes.len() >= LIMIT {
                return Err("Android H.264 packet exceeds the size limit".into());
            }
            searched = self.bytes.len().saturating_sub(3);
            let mut input = [0; 32 * 1024];
            let length = self
                .reader
                .read(&mut input)
                .map_err(|error| error.to_string())?;
            self.ended = length == 0;
            self.bytes.extend_from_slice(&input[..length]);
        }
    }
}

fn start_code(bytes: &[u8], from: usize) -> Option<(usize, usize)> {
    let index = bytes
        .get(from..)?
        .windows(3)
        .position(|bytes| bytes == [0, 0, 1])?
        + from;
    let start = if index > 0 && bytes[index - 1] == 0 {
        index - 1
    } else {
        index
    };
    Some((start, index + 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_three_and_four_byte_annex_b_headers_without_retaining_headers() {
        let mut stream = AnnexB {
            reader: &[0, 0, 0, 1, 0x67, 3, 0, 0, 1, 0x68, 4, 0, 0, 0, 1, 0x65, 5][..],
            bytes: Vec::new(),
            ended: false,
        };
        assert_eq!(stream.nal().unwrap(), Some(vec![0x67, 3]));
        assert_eq!(stream.nal().unwrap(), Some(vec![0x68, 4]));
        assert_eq!(stream.nal().unwrap(), Some(vec![0x65, 5]));
        assert!(stream.nal().unwrap().is_none());
    }
}
