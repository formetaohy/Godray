pub struct Writer {
    bytes: Vec<u8>,
    pos: usize,
    blocks: Vec<(u32, usize)>,
}

impl Default for Writer {
    fn default() -> Self {
        Writer {
            bytes: b"BC\xc0\xde".to_vec(),
            pos: 32,
            blocks: Vec::new(),
        }
    }
}

impl Writer {
    pub fn new() -> Self {
        Writer::default()
    }

    fn write_bits(&mut self, value: u64, width: u32) {
        for index in 0..width {
            let byte_pos = self.pos / 8;
            while byte_pos >= self.bytes.len() {
                self.bytes.push(0);
            }
            if (value >> index) & 1 == 1 {
                self.bytes[byte_pos] |= 1 << (self.pos % 8);
            }
            self.pos += 1;
        }
    }

    fn write_vbr(&mut self, mut value: u64, width: u32) {
        let payload = width - 1;
        loop {
            let chunk = value & ((1u64 << payload) - 1);
            value >>= payload;
            let continuation = u64::from(value != 0) << payload;
            self.write_bits(chunk | continuation, width);
            if value == 0 {
                break;
            }
        }
    }

    fn align32(&mut self) {
        while !self.pos.is_multiple_of(32) {
            self.write_bits(0, 1);
        }
    }

    fn width(&self) -> u32 {
        self.blocks.last().map(|(width, _)| *width).unwrap_or(2)
    }

    pub fn begin_block(&mut self, id: u32, width: u32) {
        self.write_bits(1, self.width());
        self.write_vbr(u64::from(id), 8);
        self.write_vbr(u64::from(width), 4);
        self.align32();
        let len_pos = self.pos / 8;
        self.pos += 32;
        self.blocks.push((width, len_pos));
    }

    pub fn end_block(&mut self) {
        let width = self.width();
        self.write_bits(0, width);
        self.align32();
        let Some((_, len_pos)) = self.blocks.pop() else {
            return;
        };
        let end_byte = self.pos / 8;
        let words = u32::try_from((end_byte - len_pos - 4) / 4).expect("block length fits u32");
        self.bytes[len_pos..len_pos + 4].copy_from_slice(&words.to_le_bytes());
    }

    pub fn record(&mut self, code: u32, fields: &[u64]) {
        self.write_bits(3, self.width());
        self.write_vbr(u64::from(code), 6);
        self.write_vbr(fields.len() as u64, 6);
        for field in fields {
            self.write_vbr(*field, 6);
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.align32();
        self.bytes.truncate(self.pos / 8);
        self.bytes
    }
}

fn signed_encode(value: i64) -> u64 {
    if value < 0 {
        ((-value) as u64) << 1 | 1
    } else {
        (value as u64) << 1
    }
}

fn chars(text: &[u8]) -> Vec<u64> {
    text.iter().map(|byte| u64::from(*byte)).collect()
}

pub fn sample_kernel() -> Vec<u8> {
    let mut writer = Writer::new();
    writer.begin_block(8, 3);
    writer.record(1, &[1]);
    writer.record(2, &chars(b"air64-apple-macosx14.0.0"));
    writer.record(16, &chars(b"sample.metal"));

    writer.begin_block(17, 3);
    writer.record(1, &[9]);
    writer.record(2, &[]);
    writer.record(7, &[32]);
    writer.record(3, &[]);
    writer.record(25, &[0]);
    writer.record(25, &[1]);
    writer.record(25, &[2]);
    writer.record(21, &[0, 0, 3, 3, 1]);
    writer.record(21, &[0, 0]);
    writer.end_block();

    let mut function_fields = vec![6u64, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    function_fields.extend(chars(b"main"));
    writer.record(8, &function_fields);

    writer.begin_block(11, 3);
    writer.record(1, &[1]);
    writer.record(4, &[signed_encode(0)]);
    writer.record(4, &[signed_encode(1)]);
    writer.record(1, &[2]);
    writer.record(4, &[signed_encode(16)]);
    writer.end_block();

    writer.begin_block(10, 3);
    writer.record(3, &[3, 0xffff_ffff, 0, 18, 0, 14]);
    writer.record(3, &[4, 1, 1, 1, 64]);
    writer.end_block();

    writer.begin_block(9, 3);
    writer.record(2, &[3, 4]);
    writer.end_block();

    writer.begin_block(12, 3);
    writer.record(1, &[1]);
    writer.record(20, &[3, 2, 3, 1, 0]);
    writer.record(2, &[1, 2, 0]);
    writer.record(44, &[4, 2, 3, 1, 0]);
    writer.record(10, &[]);
    writer.end_block();

    writer.end_block();
    writer.finish()
}
