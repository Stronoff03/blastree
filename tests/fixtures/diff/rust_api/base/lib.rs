//! A small client library.

pub use pricing::{discount, price_of};

/// Client options. Not buildable with a literal outside the crate.
pub struct Options {
    pub timeout: u32,
    #[serde(rename = "r")]
    pub retries: u32,
    name: String,
}

/// Every field is public, so callers build it with a literal.
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone)]
pub struct Config(pub u8);

pub enum Shape {
    Circle(f64),
    Square(f64),
}

#[non_exhaustive]
pub enum Event {
    Start,
    Stop,
}

pub enum Level {
    Low = 1,
    High = 2,
}

pub trait Store {
    fn get(&self, id: u64) -> Option<u8>;

    fn all(&self) -> Vec<u8> {
        Vec::new()
    }
}

pub trait Cache: Send {}

pub struct Client {
    opts: Options,
}

impl Client {
    pub fn new(opts: Options, name: &str) -> Self {
        let _ = name;
        Client { opts }
    }

    pub fn get(&self, url: &str) -> Option<String> {
        if self.opts.timeout > 0 {
            return None;
        }
        Some(url.to_string())
    }

    pub fn fetch(&self) -> u32 {
        self.opts.retries
    }

    fn bump(values: &[u32]) -> Vec<u32> {
        values.iter().map(|x| x + 1).collect()
    }
}

pub(crate) fn internal(a: u32) -> u32 {
    a * 2
}

pub fn format(a: i32, b: i32) -> i32 {
    a + b
}

pub struct Pair(pub u8, u8);

pub struct Token {
    pub id: u32,
}

pub struct Limits {
    pub max: u32,
}
