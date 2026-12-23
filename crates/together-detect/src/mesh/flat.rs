//! Just enough of FlatBuffers to read the embedded TensorFlow Lite models.
//! The files are part of the program, so a wrong offset is a bug and panics.

#[derive(Clone, Copy)]
pub struct Table<'a> {
    buf: &'a [u8],
    at: usize,
}

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("four bytes")) as usize
}

impl<'a> Table<'a> {
    pub fn root(buf: &'a [u8]) -> Self {
        Table {
            buf,
            at: u32_at(buf, 0),
        }
    }

    /// Position of a field, `None` if it has its default value.
    fn field(&self, n: usize) -> Option<usize> {
        let back = i32::from_le_bytes(self.buf[self.at..self.at + 4].try_into().ok()?);
        let vtable = (self.at as i64 - i64::from(back)) as usize;
        let u16_at = |at: usize| usize::from(self.buf[at]) | usize::from(self.buf[at + 1]) << 8;
        let slot = 4 + n * 2;
        if slot >= u16_at(vtable) {
            return None;
        }
        let off = u16_at(vtable + slot);
        (off != 0).then_some(self.at + off)
    }

    pub fn byte(&self, n: usize) -> u8 {
        self.field(n).map_or(0, |at| self.buf[at])
    }

    pub fn int(&self, n: usize) -> i32 {
        self.field(n).map_or(0, |at| u32_at(self.buf, at) as i32)
    }

    pub fn table(&self, n: usize) -> Option<Table<'a>> {
        let at = self.field(n)?;
        Some(Table {
            buf: self.buf,
            at: at + u32_at(self.buf, at),
        })
    }

    /// Start of the elements and their number.
    fn vector(&self, n: usize) -> (usize, usize) {
        let Some(at) = self.field(n) else {
            return (0, 0);
        };
        let v = at + u32_at(self.buf, at);
        (v + 4, u32_at(self.buf, v))
    }

    pub fn ints(&self, n: usize) -> Vec<i32> {
        let (at, len) = self.vector(n);
        (0..len)
            .map(|i| u32_at(self.buf, at + i * 4) as i32)
            .collect()
    }

    pub fn bytes(&self, n: usize) -> &'a [u8] {
        let (at, len) = self.vector(n);
        &self.buf[at..at + len]
    }

    pub fn tables(&self, n: usize) -> Vec<Table<'a>> {
        let (at, len) = self.vector(n);
        (0..len)
            .map(|i| {
                let p = at + i * 4;
                Table {
                    buf: self.buf,
                    at: p + u32_at(self.buf, p),
                }
            })
            .collect()
    }
}
