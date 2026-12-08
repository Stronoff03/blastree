//! A small client library.

pub use pricing::price_of;

/// Client options. Not buildable with a literal outside the crate.
pub struct Options {
    pub timeout: u32,
    #[serde(rename = "retries")]
    pub retries: u64,
    name: Option<String>,
    debug: bool,
}

/// Every field is public, so callers build it with a literal.
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

#[derive(Debug)]
pub struct Config(pub u8);

pub enum Shape {
    Circle(f64),
    Square(f64),
    Triangle(f64, f64),
}

#[non_exhaustive]
pub enum Event {
    Start,
    Stop,
    Pause,
}

pub enum Level {
    Low = 1,
    High = 3,
}

pub trait Store {
    fn get(&self, id: u64) -> Option<u8>;

    fn all(&self) -> Vec<u8>;

    fn put(&mut self, value: u8);

    fn len(&self) -> usize {
        0
    }
}

pub trait Cache: Send + Sync {}

pub struct Client {
    opts: Options,
}

impl Client {
    pub fn new(opts: Options) -> Self {
        Client { opts }
    }

    pub fn get(&mut self, url: &str) -> Option<String> {
        if self.opts.timeout > 0 {
            return None;
        }
        Some(url.to_string())
    }

    pub async fn fetch(&self) -> u64 {
        self.opts.retries
    }

    fn bump(values: &[u32]) -> Vec<u32> {
        values.iter().map(|v| v + 1).collect()
    }
}

pub(crate) fn internal(a: u32, b: u32) -> u32 {
    a * b
}

pub fn format(a:i32,b:i32)->i32{
    a+b
}

pub struct Pair(pub u8, pub u8);

#[non_exhaustive]
pub struct Token {
    pub id: u32,
}

pub struct Limits {
    pub(crate) max: u32,
}
