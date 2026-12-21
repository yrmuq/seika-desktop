// Voice notes share the same 48 kHz capture processing and playout devices as calls.
use super::*;
use ogg::{
    PacketReader,
    PacketWriteEndInfo::{EndPage, EndStream, NormalPacket},
    PacketWriter,
};
use opus::{Application, Channels, Decoder, Encoder};
use std::io::{Cursor, Error as IoError, Result as IoResult};

const FRAME: usize = 960;
const LIMIT: usize = 48_000 * 1800;
const SERIAL: u32 = 1;

struct Mux {
    codec: Encoder,
    writer: PacketWriter<'static, Vec<u8>>,
    pending: Vec<i16>,
    samples: usize,
    skip: usize,
}

impl Mux {
    fn new() -> IoResult<Self> {
        let mut codec =
            Encoder::new(48000, Channels::Mono, Application::Voip).map_err(IoError::other)?;
        codec
            .set_bitrate(opus::Bitrate::Bits(48000))
            .map_err(IoError::other)?;
        let skip = codec.get_lookahead().map_err(IoError::other)? as u16;
        let mut writer = PacketWriter::new(Vec::new());
        let mut header = b"OpusHead\x01\x01".to_vec();
        header.extend(skip.to_le_bytes());
        header.extend(48000u32.to_le_bytes());
        header.extend([0; 3]);
        writer.write_packet(header, SERIAL, EndPage, 0)?;
        writer.write_packet(
            b"OpusTags\x05\0\0\0Seika\0\0\0\0".to_vec(),
            SERIAL,
            EndPage,
            0,
        )?;
        Ok(Self {
            codec,
            writer,
            pending: Vec::new(),
            samples: 0,
            skip: usize::from(skip),
        })
    }
    fn push(&mut self, stereo: &[i16]) -> IoResult<()> {
        self.pending.extend(
            stereo
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| ((i32::from(p[0]) + i32::from(p[1])) / 2) as i16),
        );
        while self.pending.len() >= FRAME {
            self.packet(None)?;
        }
        Ok(())
    }
    fn packet(&mut self, end: Option<usize>) -> IoResult<()> {
        let encoded = self
            .codec
            .encode_vec(&self.pending[..FRAME], 4000)
            .map_err(IoError::other)?;
        self.pending.drain(..FRAME);
        self.samples += FRAME;
        let kind = if end.is_some() {
            EndStream
        } else if self.samples.is_multiple_of(48000) {
            EndPage
        } else {
            NormalPacket
        };
        self.writer
            .write_packet(encoded, SERIAL, kind, end.unwrap_or(self.samples) as u64)
    }
    fn finish(mut self) -> IoResult<Vec<u8>> {
        let len = self.samples + self.pending.len();
        if len == 0 {
            return Err(IoError::other("empty recording"));
        }
        let end = len + self.skip;
        self.pending
            .resize((end - self.samples).next_multiple_of(FRAME), 0);
        while self.pending.len() > FRAME {
            self.packet(None)?;
        }
        self.packet(Some(end))?;
        Ok(self.writer.into_inner())
    }
}

pub async fn record(audio: AudioSettings, stop: Arc<AtomicBool>) -> IoResult<Vec<u8>> {
    let mut mux = Mux::new()?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let (mic, thread) = start_capture(
        stop.clone(),
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicU32::new(audio.mic_volume_percent.into())),
        Arc::new(AtomicU8::new(audio.noise_suppression_level)),
        Arc::new(AtomicU8::new(audio.click_suppression)),
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let result = async {
        while !stop.load(Ordering::Relaxed) && mux.samples < LIMIT {
            match tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
                Ok(Some(pcm)) => mux.push(&pcm)?,
                _ if stop.load(Ordering::Relaxed) => break,
                _ => return Err(IoError::other("capture unavailable")),
            }
        }
        mux.finish()
    }
    .await;
    stop.store(true, Ordering::Relaxed);
    drop(mic);
    drop(rx);
    if let Some(t) = thread {
        let _ = tokio::task::spawn_blocking(move || t.join()).await;
    }
    result
}

struct Reader {
    packets: PacketReader<Cursor<Arc<[u8]>>>,
    serial: u32,
    skip: usize,
    codec: Decoder,
    total: usize,
    done: bool,
}
impl Reader {
    fn open(data: impl Into<Arc<[u8]>>) -> IoResult<Self> {
        let mut packets = PacketReader::new(Cursor::new(data.into()));
        let head = packets.read_packet_expected().map_err(IoError::other)?;
        let tags = packets.read_packet_expected().map_err(IoError::other)?;
        if head.data.len() < 19
            || !head.data.starts_with(b"OpusHead")
            || !matches!(head.data[9], 1 | 2)
            || head.data[18] != 0
            || !tags.data.starts_with(b"OpusTags")
            || tags.stream_serial() != head.stream_serial()
        {
            return Err(IoError::other("invalid Opus headers"));
        }
        Ok(Self {
            packets,
            serial: head.stream_serial(),
            skip: u16::from_le_bytes([head.data[10], head.data[11]]) as usize,
            codec: Decoder::new(48000, Channels::Mono).map_err(IoError::other)?,
            total: 0,
            done: false,
        })
    }
    // Retain at least 80 ms of decoder history at the seek point.
    fn seek(&mut self, ms: u32) -> IoResult<()> {
        self.skip += ms.min(1800000) as usize * 48;
        while self.skip > 9600 {
            let Some(p) = self.packets.read_packet().map_err(IoError::other)? else {
                self.done = true;
                break;
            };
            if p.stream_serial() != self.serial || p.data.is_empty() {
                return Err(IoError::other("invalid Opus stream"));
            }
            let count = self.codec.get_nb_samples(&p.data).map_err(IoError::other)?;
            self.total += count;
            self.skip = self.skip.saturating_sub(count);
        }
        Ok(())
    }
    fn next(&mut self, pcm: &mut [i16]) -> IoResult<Option<std::ops::Range<usize>>> {
        if self.done {
            return Ok(None);
        }
        let Some(p) = self.packets.read_packet().map_err(IoError::other)? else {
            return Ok(None);
        };
        if p.stream_serial() != self.serial || self.total > LIMIT + 48000 || p.data.is_empty() {
            return Err(IoError::other("invalid Opus stream"));
        }
        let count = self
            .codec
            .decode(&p.data, pcm, false)
            .map_err(IoError::other)?;
        self.done = p.last_in_stream();
        let end = if self.done {
            count.min((p.absgp_page() as usize).saturating_sub(self.total))
        } else {
            count
        };
        self.total += count;
        let start = end.min(self.skip);
        self.skip = self.skip.saturating_sub(count);
        Ok(Some(start..end))
    }
}

pub fn waveform(data: Arc<[u8]>) -> IoResult<crate::rtc::VoiceShape> {
    let mut reader = Reader::open(data)?;
    let mut samples = [0; 5760];
    let mut envelope = Vec::new();
    let mut count = 0usize;
    while let Some(range) = reader.next(&mut samples)? {
        for &v in &samples[range] {
            if count.is_multiple_of(480) {
                envelope.push(0u16)
            }
            let peak = &mut envelope[count / 480];
            *peak = (*peak).max(v.unsigned_abs());
            count += 1;
        }
    }
    if count == 0 {
        return Err(IoError::other("empty voice note"));
    }
    let mut peaks = [0; 40];
    let max = f32::from(*envelope.iter().max().unwrap()).max(1.);
    for (i, p) in peaks.iter_mut().enumerate() {
        let start = i * envelope.len() / 40;
        let end = ((i + 1) * envelope.len() / 40).max(start + 1);
        *p = ((f32::from(*envelope[start..end].iter().max().unwrap()) / max).sqrt() * 255.).round()
            as u8;
    }
    Ok(crate::rtc::VoiceShape {
        peaks,
        duration_ms: (count / 48) as u32,
    })
}

pub async fn play(
    data: Arc<[u8]>,
    stop: Arc<AtomicBool>,
    control: Arc<Mutex<crate::rtc::VoicePosition>>,
) -> IoResult<()> {
    let mut reader = Reader::open(data.clone())?;
    let mut stretch =
        wsola::TimeStretch::new(48000u32.try_into().unwrap(), 1u16.try_into().unwrap())
            .map_err(IoError::other)?;
    let mut stretched = vec![0.; stretch.min_output_buff_size() * 12];
    let mixer: SharedAudioMixer = Arc::new(Mutex::new(HashMap::new()));
    let output = start_audio_playout(mixer.clone(), Arc::new(AtomicU32::new(100)), stop.clone());
    let result = async {
        let mut pcm = [0; 5760];
        let mut waiting = 0;
        let mut speed = 10;
        let mut pos = 0u32;
        let mut finished = false;
        while !stop.load(Ordering::Relaxed) {
            let queued = mixer
                .lock()
                .map_err(|_| IoError::other("playout"))?
                .values()
                .map(|b| b.frames.len())
                .sum::<usize>();
            let (paused, next, seek) = {
                let mut c = control.lock().map_err(|_| IoError::other("controls"))?;
                let seek = c.seek.take();
                c.elapsed_ms = seek.unwrap_or_else(|| {
                    pos.saturating_sub(((queued + stretch.buffered()) / 48) as u32)
                });
                (c.paused, c.speed.max(10), seek)
            };
            if let Some(ms) = seek {
                reader = Reader::open(data.clone())?;
                reader.seek(ms)?;
                pos = ms;
                finished = false;
                stretch.reset();
                mixer.lock().map_err(|_| IoError::other("playout"))?.clear();
                continue;
            }
            if paused {
                tokio::time::sleep(Duration::from_millis(30)).await;
                continue;
            }
            if queued > 2880 || finished && queued > 0 {
                tokio::time::sleep(Duration::from_millis(8)).await;
                waiting += 1;
                if waiting > 400 {
                    return Err(IoError::other("playout unavailable"));
                }
                continue;
            }
            if finished {
                break;
            }
            waiting = 0;
            if speed != next {
                speed = next;
                stretch.reset();
                stretch.set_tempo(f32::from(speed) / 10.);
            }
            let samples = reader.next(&mut pcm)?;
            finished = samples.is_none();
            let mono = &pcm[samples.unwrap_or(0..0)];
            pos += mono.len() as u32 / 48;
            let mut tracks = mixer.lock().map_err(|_| IoError::other("playout"))?;
            let buffer = tracks
                .entry(String::new())
                .or_insert_with(AudioTrackBuffer::new);
            if speed == 10 {
                buffer.frames.extend(mono.iter().map(|&v| [v, v]));
            } else {
                if finished {
                    stretch.set_draining()
                } else {
                    stretch.push(
                        &mono
                            .iter()
                            .map(|&x| f32::from(x) / 32768.)
                            .collect::<Vec<_>>(),
                    );
                }
                let n = stretch.pull(&mut stretched).unwrap_or_default();
                buffer
                    .frames
                    .extend(stretched[..n].iter().map(|x| [(x * 32768.) as i16; 2]));
            }
            buffer.primed = true;
        }
        Ok(())
    }
    .await;
    stop.store(true, Ordering::Relaxed);
    output.shutdown().await;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waveform_and_seek_follow_decoded_samples() {
        let mut mux = Mux::new().unwrap();
        mux.push(&vec![0; 48000]).unwrap();
        let tone: Vec<_> = (0..24000)
            .flat_map(|i| [((i as f32 * 0.062).sin() * 14000.) as i16; 2])
            .collect();
        mux.push(&tone).unwrap();
        let data: Arc<[u8]> = mux.finish().unwrap().into();
        let shape = waveform(data.clone()).unwrap();
        assert_eq!(shape.duration_ms, 1000);
        assert!(shape.peaks[..17].iter().all(|&v| v < 10));
        assert!(shape.peaks[23..].iter().all(|&v| v > 160));
        let mut reader = Reader::open(data).unwrap();
        reader.seek(700).unwrap();
        let mut scratch = [0; 5760];
        let mut n = 0;
        while let Some(range) = reader.next(&mut scratch).unwrap() {
            n += range.len();
        }
        assert_eq!(n, 14400);
    }
    #[test]
    fn round_trip_preserves_duration_and_audio() {
        for n in [480, 960, 1800, 48510] {
            let input: Vec<_> = (0..n)
                .flat_map(|i| [((i as f32 * 0.062).sin() * 14000.) as i16; 2])
                .collect();
            let mut mux = Mux::new().unwrap();
            for chunk in input.chunks(960) {
                mux.push(chunk).unwrap();
            }
            let mut reader = Reader::open(mux.finish().unwrap()).unwrap();
            let mut pcm = [0; 5760];
            let mut output = vec![];
            while let Some(range) = reader.next(&mut pcm).unwrap() {
                output.extend_from_slice(&pcm[range]);
            }
            assert_eq!(output.len(), n);
            assert!(output.iter().any(|v| v.unsigned_abs() > 3000));
        }
        assert!(Reader::open(vec![0; 64]).is_err());
    }
}
