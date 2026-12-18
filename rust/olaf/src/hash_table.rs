// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// This file follows c-algorithms hash-table.c, which carries this notice:
//
// Copyright (c) 2005-2008, Simon Howard
//
// Permission to use, copy, modify, and/or distribute this software
// for any purpose with or without fee is hereby granted, provided
// that the above copyright notice and this permission notice appear
// in all copies.
//
// THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL
// WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
// AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR
// CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM
// LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT,
// NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN
// CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

//! Chained hash table with the iteration order of Simon Howard's
//! c-algorithms `hash-table.c`, which the C matcher uses.
//!
//! Result order among equal match counts depends on that iteration order, so
//! this keeps its prime sizes, its growth rule (enlarge when more than a
//! third full) and its chains (new entries at the head).

const PRIMES: [u32; 24] = [
    193, 389, 769, 1543, 3079, 6151, 12289, 24593, 49157, 98317, 196613, 393241, 786433, 1572869,
    3145739, 6291469, 12582917, 25165843, 50331653, 100663319, 201326611, 402653189, 805306457,
    1610612741,
];

/// A `u64`-keyed table. Each chain is stored tail first, so the last element
/// of a bucket is the head of its C chain.
pub struct HashTable<V> {
    table: Vec<Vec<(u64, V)>>,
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
        let mut t = HashTable {
            table: Vec::new(),
            entries: 0,
            prime_index: 0,
        };
        t.allocate();
        t
    }

    fn allocate(&mut self) {
        let size = if self.prime_index < PRIMES.len() {
            PRIMES[self.prime_index] as usize
        } else {
            self.entries as usize * 10
        };
        self.table = (0..size).map(|_| Vec::new()).collect();
    }

    fn index(&self, key: u64) -> usize {
        (hash(key) % self.table.len() as u32) as usize
    }

    fn enlarge(&mut self) {
        let old = std::mem::take(&mut self.table);
        self.prime_index += 1;
        self.allocate();
        for chain in old {
            // Walk each old chain from its head, linking every entry at the
            // head of its new chain.
            for (key, value) in chain.into_iter().rev() {
                let i = self.index(key);
                self.table[i].push((key, value));
            }
        }
    }

    /// The value for `key`.
    pub fn get_mut(&mut self, key: u64) -> Option<&mut V> {
        let i = self.index(key);
        self.table[i]
            .iter_mut()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    }

    /// Inserts a key that is not in the table yet.
    pub fn insert_new(&mut self, key: u64, value: V) {
        if (self.entries as u64 * 3) / self.table.len() as u64 > 0 {
            self.enlarge();
        }
        let i = self.index(key);
        self.table[i].push((key, value));
        self.entries += 1;
    }

    /// Visits every entry in C iteration order.
    pub fn iter(&self) -> impl Iterator<Item = (u64, &V)> {
        self.table
            .iter()
            .flat_map(|chain| chain.iter().rev().map(|(k, v)| (*k, v)))
    }

    /// Removes the entries for which `remove` returns true.
    pub fn remove_where(&mut self, mut remove: impl FnMut(&V) -> bool) {
        let mut removed = 0;
        for chain in &mut self.table {
            chain.retain(|(_, v)| {
                let r = remove(v);
                removed += r as u32;
                !r
            });
        }
        self.entries -= removed;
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
