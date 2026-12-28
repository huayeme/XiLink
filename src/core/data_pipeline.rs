use std::collections::VecDeque;

pub(crate) fn incomplete_utf8_suffix(bytes: &[u8]) -> usize {
    let start = bytes.len().saturating_sub(3);
    for offset in (start..bytes.len()).rev() {
        let first = bytes[offset];
        if first & 0xc0 != 0x80 {
            if first >= 0xc2
                && std::str::from_utf8(&bytes[offset..]).is_err_and(|err| err.error_len().is_none())
            {
                return bytes.len() - offset;
            }
            break;
        }
    }
    0
}

pub struct RingBuffer<T> {
    buffer: VecDeque<T>,
    capacity: usize,
}

impl<T> RingBuffer<T> {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "RingBuffer capacity must be > 0");
        Self {
            buffer: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    pub fn push(&mut self, item: T) -> Option<T> {
        let evicted = if self.buffer.len() == self.capacity {
            self.buffer.pop_front()
        } else {
            None
        };
        self.buffer.push_back(item);
        evicted
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn as_slices(&self) -> (&[T], &[T]) {
        self.buffer.as_slices()
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
    }
}
