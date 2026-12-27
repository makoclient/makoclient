//! Reads the numbers that Java writes.

use std::io::Read;

use crate::Result;

pub struct Input(Vec<u8>, usize);

impl Input {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes, 0)
    }

    pub fn bytes(&mut self, len: usize) -> Result<&[u8]> {
        let start = self.1;
        self.1 += len;
        Ok(self.0.get(start..self.1).ok_or("recording is cut short")?)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into()?)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn flag(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_be_bytes(self.array()?))
    }

    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_be_bytes(self.array()?))
    }

    pub fn len(&mut self) -> Result<usize> {
        Ok(usize::try_from(self.i32()?)?)
    }

    pub fn text(&mut self) -> Result<String> {
        let len = usize::from(self.u16()?);
        Ok(String::from_utf8(self.bytes(len)?.to_vec())?)
    }
}

impl Read for Input {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let read = self.0.get(self.1..).unwrap_or_default().read(out)?;
        self.1 += read;
        Ok(read)
    }
}
