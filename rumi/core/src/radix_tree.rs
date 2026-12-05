//! Radix tree for efficient prefix-based lookups.
//!
//! Provides O(k) lookup where k is the key length, with O(1) child access
//! via hash map indexing. Used by `PrefixMapMatcher` for longest-prefix-wins.

use std::collections::HashMap;

/// A radix tree (compressed trie) for efficient prefix lookups.
///
/// # Performance
///
/// - Insert: O(k) where k is key length
/// - Lookup: O(k) where k is key length
/// - Child access: O(1) via hash map
///
/// # Design (Envoy-inspired)
///
/// Uses node splitting to compress common prefixes, minimizing memory
/// and traversal depth. Each node stores its prefix edge and uses a
/// hash map for O(1) child lookup by first character.
#[derive(Debug, Clone)]
pub struct RadixTree<V> {
    root: Node<V>,
}

#[derive(Debug, Clone)]
struct Node<V> {
    /// The prefix edge leading to this node. Bytes, not `String`: two keys can
    /// share the first byte of a character, so a split can fall inside one.
    prefix: Vec<u8>,
    /// Value stored at this node (if this is a "leaf" or intermediate with value).
    value: Option<V>,
    /// Children indexed by first byte of their prefix.
    children: HashMap<u8, Node<V>>,
}

impl<V> Default for RadixTree<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> RadixTree<V> {
    /// Create an empty radix tree.
    #[must_use]
    pub fn new() -> Self {
        Self {
            root: Node::new(Vec::new()),
        }
    }

    /// Insert a key-value pair.
    ///
    /// If the key already exists, the value is replaced and the old value returned.
    pub fn insert(&mut self, key: &str, value: V) -> Option<V> {
        self.root.insert(key.as_bytes(), value)
    }

    /// Number of stored values.
    #[must_use]
    pub fn len(&self) -> usize {
        self.root.count()
    }

    /// Returns `true` if the tree stores no values.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every stored value, in unspecified order.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        let mut out = Vec::new();
        self.root.collect_values(&mut out);
        out.into_iter()
    }

    /// Longest matching prefix, with the key that matched.
    ///
    /// The winning key is by definition a prefix of `key`, so it is returned as
    /// a slice of the input rather than stored on every node. Traces need it:
    /// "`/api/v2` won for `/api/v2/users`" is the whole non-obvious step of a
    /// prefix lookup, and a trace without it explains nothing.
    #[must_use]
    pub fn find_longest_prefix_entry<'a>(&'a self, key: &'a str) -> Option<(&'a str, &'a V)> {
        self.root.find_longest_prefix_entry(key)
    }

    /// Find the value for an exact key match.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&V> {
        self.root.get(key.as_bytes())
    }

    /// Find the value with the longest key that is a prefix of the input.
    ///
    /// # Example
    ///
    /// ```
    /// use rumi::RadixTree;
    ///
    /// let mut tree = RadixTree::new();
    /// tree.insert("/", "root");
    /// tree.insert("/api", "api");
    /// tree.insert("/api/v2", "api_v2");
    ///
    /// assert_eq!(tree.find_longest_prefix("/api/v2/users"), Some(&"api_v2"));
    /// assert_eq!(tree.find_longest_prefix("/api/v1/users"), Some(&"api"));
    /// assert_eq!(tree.find_longest_prefix("/other"), Some(&"root"));
    /// assert_eq!(tree.find_longest_prefix("nope"), None);
    /// ```
    #[must_use]
    pub fn find_longest_prefix(&self, key: &str) -> Option<&V> {
        self.root.find_longest_prefix(key.as_bytes())
    }

    /// The largest total `cost` over a chain of stored keys, each a prefix of
    /// the next: what one lookup can visit when every miss falls through to
    /// the next shorter prefix (D-055). Iterative, since a chain of keys like
    /// `a`, `aa`, `aaa` makes the tree as deep as its longest key.
    pub fn max_chain_cost(&self, cost: &impl Fn(&V) -> usize) -> usize {
        let mut dearest = 0;
        let mut stack = vec![(&self.root, 0)];
        while let Some((node, above)) = stack.pop() {
            let here = above + node.value.as_ref().map_or(0, cost);
            dearest = dearest.max(here);
            stack.extend(node.children.values().map(|child| (child, here)));
        }
        dearest
    }

    /// Every entry whose key is a prefix of the input, longest first, each
    /// with the key that matched.
    ///
    /// This is the lookup a prefix tree evaluates over: the longest entry is
    /// tried first, and when its nested matcher produces nothing the next
    /// shorter one is tried (D-055).
    #[must_use]
    pub fn find_all_prefix_entries<'a>(&'a self, key: &'a str) -> Vec<(&'a str, &'a V)> {
        let mut entries = self.root.find_all_prefix_entries(key);
        entries.reverse();
        entries
    }
}

impl<V> Node<V> {
    fn new(prefix: Vec<u8>) -> Self {
        Self {
            prefix,
            value: None,
            children: HashMap::new(),
        }
    }

    fn insert(&mut self, key: &[u8], value: V) -> Option<V> {
        // Key exhausted - store value here
        if key.is_empty() {
            return self.value.replace(value);
        }

        let first_byte = key[0];

        // Check if we have a child with this first character
        if let Some(child) = self.children.get_mut(&first_byte) {
            let common_len = common_prefix_len(key, &child.prefix);

            if common_len == child.prefix.len() {
                // Child prefix fully matches, recurse with remaining key
                return child.insert(&key[common_len..], value);
            }

            // Need to split: create intermediate node
            let mut split_node = Node::new(key[..common_len].to_vec());

            // Move child under split node with truncated prefix
            let mut old_child = self.children.remove(&first_byte).unwrap();
            old_child.prefix = old_child.prefix[common_len..].to_vec();
            let old_child_first = old_child.prefix[0];
            split_node.children.insert(old_child_first, old_child);

            // Insert new value
            if common_len == key.len() {
                // Key exactly matches split point
                split_node.value = Some(value);
            } else {
                // Create new leaf for remaining key
                let remaining = &key[common_len..];
                let mut new_leaf = Node::new(remaining.to_vec());
                new_leaf.value = Some(value);
                split_node
                    .children
                    .insert(remaining[0], new_leaf);
            }

            self.children.insert(first_byte, split_node);
            None
        } else {
            // No matching child, create new leaf
            let mut new_node = Node::new(key.to_vec());
            new_node.value = Some(value);
            self.children.insert(first_byte, new_node);
            None
        }
    }

    fn get(&self, key: &[u8]) -> Option<&V> {
        if key.is_empty() {
            return self.value.as_ref();
        }

        let first_byte = key[0];
        let child = self.children.get(&first_byte)?;

        // Check prefix match
        if key.starts_with(&child.prefix) {
            child.get(&key[child.prefix.len()..])
        } else {
            None
        }
    }

    fn find_longest_prefix(&self, key: &[u8]) -> Option<&V> {
        let mut current = self;
        let mut remaining = key;
        let mut last_match: Option<&V> = None;

        // Check root value
        if current.value.is_some() {
            last_match = current.value.as_ref();
        }

        loop {
            if remaining.is_empty() {
                break;
            }

            let first_byte = remaining[0];
            let Some(child) = current.children.get(&first_byte) else {
                break;
            };

            // Check if child prefix matches
            if remaining.starts_with(&child.prefix) {
                remaining = &remaining[child.prefix.len()..];
                current = child;

                if current.value.is_some() {
                    last_match = current.value.as_ref();
                }
            } else {
                break;
            }
        }

        last_match
    }

    fn count(&self) -> usize {
        usize::from(self.value.is_some()) + self.children.values().map(Node::count).sum::<usize>()
    }

    fn collect_values<'a>(&'a self, out: &mut Vec<&'a V>) {
        if let Some(ref v) = self.value {
            out.push(v);
        }
        for child in self.children.values() {
            child.collect_values(out);
        }
    }

    fn find_longest_prefix_entry<'a>(&'a self, key: &'a str) -> Option<(&'a str, &'a V)> {
        let mut current = self;
        let mut consumed = 0usize;
        let mut last: Option<(usize, &V)> = None;

        if let Some(ref v) = current.value {
            last = Some((0, v));
        }

        loop {
            let remaining = &key.as_bytes()[consumed..];
            if remaining.is_empty() {
                break;
            }

            let first_byte = remaining[0];
            let Some(child) = current.children.get(&first_byte) else {
                break;
            };

            if remaining.starts_with(&child.prefix) {
                consumed += child.prefix.len();
                current = child;
                if let Some(ref v) = current.value {
                    last = Some((consumed, v));
                }
            } else {
                break;
            }
        }

        last.map(|(n, v)| (&key[..n], v))
    }

    fn find_all_prefix_entries<'a>(&'a self, key: &'a str) -> Vec<(&'a str, &'a V)> {
        let mut current = self;
        let mut consumed = 0usize;
        let mut found = Vec::new();

        if let Some(ref v) = current.value {
            found.push((&key[..0], v));
        }

        loop {
            let remaining = &key.as_bytes()[consumed..];
            if remaining.is_empty() {
                break;
            }

            let first_byte = remaining[0];
            let Some(child) = current.children.get(&first_byte) else {
                break;
            };

            if remaining.starts_with(&child.prefix) {
                consumed += child.prefix.len();
                current = child;
                if let Some(ref v) = current.value {
                    found.push((&key[..consumed], v));
                }
            } else {
                break;
            }
        }

        found
    }
}

/// Find the length of the common prefix between two byte strings.
#[inline]
fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_sharing_the_first_byte_of_a_character_do_not_split_inside_it() {
        let mut tree = RadixTree::new();
        tree.insert("é", 1);
        tree.insert("è", 2);
        tree.insert("éa", 3);

        assert_eq!(tree.get("é"), Some(&1));
        assert_eq!(tree.find_longest_prefix("èx"), Some(&2));
        assert_eq!(tree.find_longest_prefix_entry("éab"), Some(("éa", &3)));
        assert_eq!(tree.find_all_prefix_entries("éab"), vec![("éa", &3), ("é", &1)]);
        assert_eq!(tree.find_longest_prefix("ê"), None);
    }

    #[test]
    fn test_insert_and_get() {
        let mut tree = RadixTree::new();
        tree.insert("hello", 1);
        tree.insert("world", 2);
        tree.insert("help", 3);

        assert_eq!(tree.get("hello"), Some(&1));
        assert_eq!(tree.get("world"), Some(&2));
        assert_eq!(tree.get("help"), Some(&3));
        assert_eq!(tree.get("hell"), None);
        assert_eq!(tree.get("helper"), None);
    }

    #[test]
    fn test_prefix_splitting() {
        let mut tree = RadixTree::new();
        tree.insert("test", 1);
        tree.insert("testing", 2);
        tree.insert("team", 3);

        assert_eq!(tree.get("test"), Some(&1));
        assert_eq!(tree.get("testing"), Some(&2));
        assert_eq!(tree.get("team"), Some(&3));
    }

    #[test]
    fn test_find_longest_prefix() {
        let mut tree = RadixTree::new();
        tree.insert("/", "root");
        tree.insert("/api", "api");
        tree.insert("/api/v2", "api_v2");
        tree.insert("/api/v2/users", "users");

        assert_eq!(
            tree.find_longest_prefix("/api/v2/users/123"),
            Some(&"users")
        );
        assert_eq!(tree.find_longest_prefix("/api/v2/posts"), Some(&"api_v2"));
        assert_eq!(tree.find_longest_prefix("/api/v1"), Some(&"api"));
        assert_eq!(tree.find_longest_prefix("/other"), Some(&"root"));
        assert_eq!(tree.find_longest_prefix("/"), Some(&"root"));
        assert_eq!(tree.find_longest_prefix("nope"), None);
    }

    #[test]
    fn all_prefix_entries_come_longest_first_with_their_keys() {
        let mut tree = RadixTree::new();
        tree.insert("/", 1);
        tree.insert("/api", 2);
        tree.insert("/api/v2", 3);

        let entries = tree.find_all_prefix_entries("/api/v2/users");
        assert_eq!(entries, vec![("/api/v2", &3), ("/api", &2), ("/", &1)]);

        let entries = tree.find_all_prefix_entries("/api/v1");
        assert_eq!(entries, vec![("/api", &2), ("/", &1)]);

        assert!(tree.find_all_prefix_entries("nope").is_empty());
    }

    #[test]
    fn test_overwrite() {
        let mut tree = RadixTree::new();
        assert_eq!(tree.insert("key", 1), None);
        assert_eq!(tree.insert("key", 2), Some(1));
        assert_eq!(tree.get("key"), Some(&2));
    }

    #[test]
    fn test_empty_key() {
        let mut tree = RadixTree::new();
        tree.insert("", "root");
        assert_eq!(tree.get(""), Some(&"root"));
        assert_eq!(tree.find_longest_prefix("anything"), Some(&"root"));
    }
}
