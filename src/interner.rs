// Just a simple interner to intern the paths/names etc. that the build system processes.
//
// This makes the memory footprint smaller and also makes the program run faster because we can compare
// strings as just integers.
//
// The optimization aspect is all theory since it wasn't measured. This interner existed since the creation of the project.

use crate::hash::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Str(u32);

impl Str {
    pub fn from_usize(v: usize) -> Str {
        Str(u32::try_from(v).unwrap())
    }

    pub fn to_usize(&self) -> usize {
        usize::try_from(self.0).unwrap()
    }
}

#[derive(Clone)]
pub struct Interner {
    map: HashMap<&'static str, Str>,
    list: Vec<&'static str>,
}

impl Interner {
    pub fn new() -> Interner {
        Interner {
            map: HashMap::default(),
            list: Vec::new(),
        }
    }

    pub fn insert(&mut self, item: &str) -> Str {
        match self.map.get(item) {
            Some(idx) => *idx,
            None => {
                let item: &'static str = item.to_owned().leak();
                let out = Str::from_usize(self.list.len());
                self.list.push(item);
                self.map.insert(item, out);
                out
            }
        }
    }

    pub fn get(&self, s: Str) -> &'static str {
        self.list[s.to_usize()]
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }
}
