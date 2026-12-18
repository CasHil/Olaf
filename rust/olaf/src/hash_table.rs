//! Chained hash table with the iteration order of Simon Howard's
//! c-algorithms `hash-table.c`, which the C matcher uses.
//!
//! Result order among equal match counts depends on that iteration order, so
//! this keeps its prime sizes, its growth rule (enlarge when more than a
//! third full) and its chains (new entries at the head).

use alloc::{vec, vec::Vec};

const PRIMES: [u32; 24] = [
    193, 389, 769, 1543, 3079, 6151, 12289, 24593, 49157, 98317, 196613, 393241, 786433, 1572869,
    3145739, 6291469, 12582917, 25165843, 50331653, 100663319, 201326611, 402653189, 805306457,
    1610612741,
];

/// No entry: the end of a chain, or an empty bucket.
const NIL: u32 = u32::MAX;

struct Node<V> {
    key: u64,
    value: V,
    next: u32,
}

/// A `u64`-keyed table. Like the C table, each bucket is a singly linked
/// chain with new entries at its head. The nodes live in one slab and freed
/// nodes are reused, so memory stays at the peak number of entries plus four
/// bytes per bucket, which matters on a microcontroller.
pub struct HashTable<V> {
    heads: Vec<u32>,
    nodes: Vec<Node<V>>,
    free: u32,
    entries: u32,
    prime_index: usize,
}

#[inline]
fn hash(key: u64) -> u32 {
    (key as u32) ^ ((key >> 32) as u32)
}

impl<V> Default for HashTable<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> HashTable<V> {
    /// An empty table of 193 buckets.
    pub fn new() -> HashTable<V> {
        HashTable {
            heads: vec![NIL; PRIMES[0] as usize],
            nodes: Vec::new(),
            free: NIL,
            entries: 0,
            prime_index: 0,
        }
    }

    fn index(&self, key: u64) -> usize {
        (hash(key) % self.heads.len() as u32) as usize
    }

    fn enlarge(&mut self) {
        self.prime_index += 1;
        let size = if self.prime_index < PRIMES.len() {
            PRIMES[self.prime_index] as usize
        } else {
            self.entries as usize * 10
        };
        let old = core::mem::replace(&mut self.heads, vec![NIL; size]);
        // Walk each old chain from its head, linking every entry at the head
        // of its new chain, as the C table does.
        for head in old {
            let mut n = head;
            while n != NIL {
                let next = self.nodes[n as usize].next;
                let i = self.index(self.nodes[n as usize].key);
                self.nodes[n as usize].next = self.heads[i];
                self.heads[i] = n;
                n = next;
            }
        }
    }

    /// The value for `key`.
    pub fn get_mut(&mut self, key: u64) -> Option<&mut V> {
        let mut n = self.heads[self.index(key)];
        while n != NIL {
            if self.nodes[n as usize].key == key {
                return Some(&mut self.nodes[n as usize].value);
            }
            n = self.nodes[n as usize].next;
        }
        None
    }

    /// Inserts a key that is not in the table yet.
    pub fn insert_new(&mut self, key: u64, value: V) {
        if (self.entries as u64 * 3) / self.heads.len() as u64 > 0 {
            self.enlarge();
        }
        let i = self.index(key);
        let next = self.heads[i];
        let n = if self.free != NIL {
            let n = self.free;
            self.free = self.nodes[n as usize].next;
            self.nodes[n as usize] = Node { key, value, next };
            n
        } else {
            self.nodes.push(Node { key, value, next });
            (self.nodes.len() - 1) as u32
        };
        self.heads[i] = n;
        self.entries += 1;
    }

    /// Visits every entry in C iteration order: bucket by bucket, each chain
    /// from its head.
    pub fn iter(&self) -> impl Iterator<Item = (u64, &V)> {
        self.heads.iter().flat_map(move |&head| {
            let mut n = head;
            core::iter::from_fn(move || {
                if n == NIL {
                    return None;
                }
                let node = &self.nodes[n as usize];
                n = node.next;
                Some((node.key, &node.value))
            })
        })
    }

    /// Removes the entries for which `remove` returns true.
    pub fn remove_where(&mut self, mut remove: impl FnMut(&V) -> bool) {
        for b in 0..self.heads.len() {
            let mut prev = NIL;
            let mut n = self.heads[b];
            while n != NIL {
                let next = self.nodes[n as usize].next;
                if remove(&self.nodes[n as usize].value) {
                    if prev == NIL {
                        self.heads[b] = next;
                    } else {
                        self.nodes[prev as usize].next = next;
                    }
                    self.nodes[n as usize].next = self.free;
                    self.free = n;
                    self.entries -= 1;
                } else {
                    prev = n;
                }
                n = next;
            }
        }
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries as usize
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.entries == 0
    }
}
