//! Block-level state accumulation.

use super::{
    AccountChangeRef, AccountInfo, StateChangeSink, StateChangeSource, StorageChange, Tracked,
};
use crate::{
    bytecode::Bytecode,
    interpreter::Word,
    storage_key::{AccountKeyMap, StorageKey, WordIndexMap},
};
use alloc::vec::Vec;
use alloy_primitives::{
    Address, B256,
    map::{AddressMap, B256Map, hash_map},
};
use core::convert::Infallible;

/// Mutable block-level state accumulator.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BlockStateAccumulator {
    accounts: AddressMap<Tracked<Option<AccountInfo>>>,
    /// Storage deltas keyed by account, then slot. Accounts have no empty slot maps.
    storage: AccountKeyMap<WordIndexMap<Tracked<Word>>>,
    code: B256Map<Bytecode>,
}

impl BlockStateAccumulator {
    /// Creates an empty block state accumulator.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether the accumulator contains no state changes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty() && self.storage.is_empty() && self.code.is_empty()
    }

    /// Returns account deltas with addresses in arbitrary map order.
    #[inline]
    pub fn accounts(&self) -> impl Iterator<Item = (Address, &Tracked<Option<AccountInfo>>)> {
        self.accounts.iter().map(|(&address, delta)| (address, delta))
    }

    /// Returns storage deltas with storage keys in arbitrary map order.
    #[inline]
    pub fn storage(&self) -> impl Iterator<Item = (StorageKey, &Tracked<Word>)> {
        self.storage.iter().flat_map(|(&account, words)| {
            words.iter().map(move |(&word, delta)| (StorageKey::new(account, word), delta))
        })
    }

    /// Returns bytecode entries in arbitrary map order.
    #[inline]
    pub fn code(&self) -> impl Iterator<Item = (&B256, &Bytecode)> {
        self.code.iter()
    }

    /// Returns account deltas with addresses sorted by address.
    pub fn accounts_sorted(&self) -> Vec<(Address, &Tracked<Option<AccountInfo>>)> {
        let mut accounts = self.accounts().collect::<Vec<_>>();
        accounts.sort_by_key(|(address, _)| *address);
        accounts
    }

    /// Returns storage deltas with storage keys sorted by address and slot.
    pub fn storage_sorted(&self) -> Vec<(StorageKey, &Tracked<Word>)> {
        let mut storage = self.storage().collect::<Vec<_>>();
        storage.sort_unstable_by_key(|(key, _)| *key);
        storage
    }

    /// Returns bytecode entries sorted by code hash.
    ///
    /// The counterpart to [`Self::accounts_sorted`] and [`Self::storage_sorted`]: [`Self::code`]
    /// iterates a map, so a consumer
    /// that needs a deterministic enumeration of the whole accumulator would
    /// otherwise have to sort this one collection itself.
    pub fn code_sorted(&self) -> Vec<(&B256, &Bytecode)> {
        let mut code = self.code().collect::<Vec<_>>();
        code.sort_unstable_by_key(|(hash, _)| *hash);
        code
    }
}

impl StateChangeSink for BlockStateAccumulator {
    type Error = Infallible;

    #[inline]
    fn bytecode(&mut self, code_hash: B256, code: &Bytecode) -> Result<(), Self::Error> {
        self.code.entry(code_hash).or_insert_with(|| code.clone());
        Ok(())
    }

    fn account(&mut self, change: AccountChangeRef<'_>) -> Result<(), Self::Error> {
        let original = change.original.map(AccountInfo::clone_no_code);
        let current = change.current.map(AccountInfo::clone_no_code);
        match self.accounts.entry(change.address) {
            hash_map::Entry::Occupied(mut entry) => {
                let delta = entry.get_mut();
                delta.set_current(current);
                if !delta.is_changed() {
                    entry.remove();
                }
            }
            hash_map::Entry::Vacant(entry) => {
                if original != current {
                    entry.insert(Tracked::from_parts(original, current));
                }
            }
        }
        Ok(())
    }

    fn storage(&mut self, change: StorageChange) -> Result<(), Self::Error> {
        let slots = self.storage.entry(change.account).or_default();
        match slots.entry(change.word) {
            hash_map::Entry::Occupied(mut entry) => {
                let delta = entry.get_mut();
                delta.set_current(change.current);
                if !delta.is_changed() {
                    entry.remove();
                }
            }
            hash_map::Entry::Vacant(entry) => {
                if change.original != change.current {
                    entry.insert(Tracked::from_parts(change.original, change.current));
                }
            }
        }
        if slots.is_empty() {
            self.storage.remove(&change.account);
        }
        Ok(())
    }
}

impl StateChangeSource for BlockStateAccumulator {
    #[inline]
    fn visit<S: StateChangeSink>(&self, sink: &mut S) -> Result<(), S::Error> {
        visit_block_changes(&self.accounts, &self.storage, &self.code, sink)
    }
}

fn visit_block_changes<S: StateChangeSink>(
    accounts: &AddressMap<Tracked<Option<AccountInfo>>>,
    storage: &AccountKeyMap<WordIndexMap<Tracked<Word>>>,
    code: &B256Map<Bytecode>,
    sink: &mut S,
) -> Result<(), S::Error> {
    let mut code_entries = code.iter().collect::<Vec<_>>();
    code_entries.sort_by_key(|(code_hash, _)| **code_hash);
    for (&code_hash, code) in code_entries {
        sink.bytecode(code_hash, code)?;
    }

    let mut storage_accounts = storage.iter().collect::<Vec<_>>();
    storage_accounts.sort_unstable_by_key(|entry| *entry.0);
    let mut storage_deltas = Vec::new();
    for (&account, words) in storage_accounts {
        storage_deltas.extend(words.iter());
        storage_deltas.sort_unstable_by_key(|entry| *entry.0);
        for (&word, delta) in storage_deltas.drain(..) {
            sink.storage(StorageChange {
                account,
                word,
                original: delta.original,
                current: delta.current,
            })?;
        }
    }

    let mut account_deltas = accounts.iter().collect::<Vec<_>>();
    account_deltas.sort_by_key(|entry| *entry.0);
    for (address, delta) in account_deltas {
        sink.account(AccountChangeRef {
            address: *address,
            original: delta.original.as_ref(),
            current: delta.current.as_ref(),
            // Block-level aggregation loses per-transaction lifecycle flags.
            created: false,
            selfdestructed: false,
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Account, AccountChangeRef, AccountInfo, PendingState, StateChangeSource, StorageChange,
            StorageOverlay, StorageSlot, Tracked,
        },
        BlockStateAccumulator,
    };
    use crate::{
        interpreter::Word,
        storage_key::{AccountKey, WordIndex, account_key, word_slot},
        test_utils::storage_slot,
    };
    use alloy_primitives::{Address, map::U256Map};
    use core::convert::Infallible;

    use super::super::StateChangeSink;
    use crate::bytecode::Bytecode;
    use alloc::{vec, vec::Vec};
    use alloy_primitives::{B256, Bytes};

    #[test]
    fn code_sorted_orders_by_hash() {
        let mut block = BlockStateAccumulator::new();
        // Inserted descending, so map order cannot be mistaken for sorted order.
        for byte in [0xcc_u8, 0x11, 0x77] {
            block
                .bytecode(
                    B256::repeat_byte(byte),
                    &Bytecode::new_raw_checked(Bytes::from(vec![byte])).unwrap(),
                )
                .unwrap();
        }

        let hashes: Vec<_> = block.code_sorted().iter().map(|(hash, _)| **hash).collect();
        assert_eq!(
            hashes,
            vec![B256::repeat_byte(0x11), B256::repeat_byte(0x77), B256::repeat_byte(0xcc)]
        );
        // Same entries as the unsorted accessor, only ordered.
        assert_eq!(block.code_sorted().len(), block.code().count());
    }

    fn changes(
        address: Address,
        original: Option<AccountInfo>,
        current: Option<AccountInfo>,
        slots: U256Map<StorageSlot>,
    ) -> PendingState {
        let mut pending = PendingState::default();
        let mut account = Account::new(original, current);
        account.storage = StorageOverlay { slots, _non_exhaustive: () };
        pending.accounts.insert(address, account);
        pending
    }

    fn slot(word: WordIndex, original: Word, current: Word) -> U256Map<StorageSlot> {
        U256Map::from_iter([(word_slot(word), storage_slot(original, current))])
    }

    #[cfg(feature = "serde")]
    #[test]
    fn serde_binary_roundtrip() {
        let mut accumulator = BlockStateAccumulator::new();
        let code_hash = B256::with_last_byte(1);
        let bytecode = Bytecode::new_raw_checked(vec![0x60, 0x00].into()).unwrap();
        accumulator.bytecode(code_hash, &bytecode).unwrap();

        let encoded = postcard::to_allocvec(&accumulator).unwrap();
        let deserialized: BlockStateAccumulator = postcard::from_bytes(&encoded).unwrap();

        assert_eq!(deserialized, accumulator);
    }

    #[test]
    fn block_accumulator_collapses_create_then_delete_and_keeps_words() {
        let address = Address::repeat_byte(0x50);
        let key = 1;
        let created = AccountInfo::default().with_nonce(1);
        let mut accumulator = BlockStateAccumulator::new();

        changes(address, None, Some(created.clone()), slot(key, Word::ZERO, Word::from(7)))
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");
        changes(address, Some(created), None, U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");

        assert!(accumulator.accounts_sorted().is_empty());
        let storage = accumulator.storage_sorted();
        let storage: Vec<_> = storage.iter().map(|(key, delta)| (key.word(), **delta)).collect();
        assert_eq!(storage, [(key, Tracked::from_parts(Word::ZERO, Word::from(7)))]);
    }

    #[test]
    fn block_accumulator_preserves_original_for_delete_then_recreate() {
        let address = Address::repeat_byte(0x51);
        let key = 1;
        let original = AccountInfo::default().with_balance(Word::from(3));
        let recreated = AccountInfo::default().with_nonce(1);
        let mut accumulator = BlockStateAccumulator::new();

        let delete = changes(address, Some(original.clone()), None, U256Map::default());
        delete.visit(&mut accumulator).expect("block accumulator is infallible");

        let create =
            changes(address, None, Some(recreated.clone()), slot(key, Word::ZERO, Word::from(7)));
        create.visit(&mut accumulator).expect("block accumulator is infallible");

        let accounts = accumulator.accounts_sorted();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].1.original.as_ref(), Some(&original));
        assert_eq!(accounts[0].1.current.as_ref(), Some(&recreated));

        let storage = accumulator.storage_sorted();
        assert_eq!(storage.len(), 1);
        assert_eq!(storage[0].0.word(), key);
        assert_eq!(storage[0].1.current, Word::from(7));
    }

    /// A change a sink observed, in arrival order.
    #[derive(Debug, Eq, PartialEq)]
    enum Event {
        Storage { account: AccountKey, word: WordIndex, original: Word, current: Word },
        Account { address: Address, original: Option<AccountInfo>, current: Option<AccountInfo> },
    }

    #[derive(Default)]
    struct Recorder(Vec<Event>);

    impl StateChangeSink for Recorder {
        type Error = Infallible;

        fn account(&mut self, change: AccountChangeRef<'_>) -> Result<(), Self::Error> {
            self.0.push(Event::Account {
                address: change.address,
                original: change.original.cloned(),
                current: change.current.cloned(),
            });
            Ok(())
        }

        fn storage(&mut self, change: StorageChange) -> Result<(), Self::Error> {
            self.0.push(Event::Storage {
                account: change.account,
                word: change.word,
                original: change.original,
                current: change.current,
            });
            Ok(())
        }
    }

    fn emitted(accumulator: &BlockStateAccumulator) -> Vec<Event> {
        let mut recorder = Recorder::default();
        accumulator.visit(&mut recorder).expect("recorder is infallible");
        recorder.0
    }

    #[test]
    fn block_accumulator_emits_only_the_deletion_for_deleted_account() {
        let address = Address::from([0x58; 20]);
        let original = AccountInfo::default().with_balance(Word::from(3));
        let mut accumulator = BlockStateAccumulator::new();

        changes(address, Some(original.clone()), None, U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");

        assert_eq!(
            emitted(&accumulator),
            [Event::Account { address, original: Some(original), current: None }]
        );
    }

    #[test]
    fn block_accumulator_emits_only_the_info_of_a_revived_account() {
        // Selfdestruct followed by a revival in a later transaction of the same block (a plain
        // transfer or a re-create). Storage carries no status, so the sink sees no storage.
        let address = Address::repeat_byte(0x55);
        let original = AccountInfo::default().with_balance(Word::from(3));
        let revived = AccountInfo::default().with_balance(Word::ONE);
        let mut accumulator = BlockStateAccumulator::new();

        changes(address, Some(original.clone()), None, U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");
        changes(address, None, Some(revived.clone()), U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");
        assert_eq!(
            emitted(&accumulator),
            [Event::Account { address, original: Some(original.clone()), current: Some(revived) }]
        );

        // Reviving back to the original collapses the account delta.
        let mut collapsing = BlockStateAccumulator::new();
        changes(address, Some(original.clone()), None, U256Map::default())
            .visit(&mut collapsing)
            .expect("block accumulator is infallible");
        changes(address, None, Some(original), U256Map::default())
            .visit(&mut collapsing)
            .expect("block accumulator is infallible");
        assert!(collapsing.is_empty());
    }

    #[test]
    fn block_accumulator_keeps_earlier_words_when_deleted_account_is_recreated() {
        let address = Address::from([0x59; 20]);
        let (kept, rewritten) = (1, 2);
        let original = AccountInfo::default().with_balance(Word::from(3));
        let recreated = AccountInfo::default().with_nonce(1);
        let mut accumulator = BlockStateAccumulator::new();

        // A pre-block slot changes, then the account is deleted, then re-created with a new slot.
        changes(
            address,
            Some(original.clone()),
            Some(original.clone()),
            slot(kept, Word::from(5), Word::from(6)),
        )
        .visit(&mut accumulator)
        .expect("block accumulator is infallible");
        changes(address, Some(original.clone()), None, U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");
        changes(address, None, Some(recreated.clone()), slot(rewritten, Word::ZERO, Word::from(7)))
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");

        assert_eq!(
            emitted(&accumulator),
            [
                Event::Storage {
                    account: account_key(&address),
                    word: kept,
                    original: Word::from(5),
                    current: Word::from(6),
                },
                Event::Storage {
                    account: account_key(&address),
                    word: rewritten,
                    original: Word::ZERO,
                    current: Word::from(7),
                },
                Event::Account { address, original: Some(original), current: Some(recreated) },
            ]
        );
    }

    #[test]
    fn block_accumulator_deletion_keeps_storage_writes() {
        let address = Address::repeat_byte(0x56);
        let key = 1;
        let original = AccountInfo::default().with_balance(Word::from(3));
        let mut accumulator = BlockStateAccumulator::new();

        changes(address, Some(original), None, slot(key, Word::from(5), Word::from(7)))
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");

        let accounts = accumulator.accounts_sorted();
        assert_eq!(accounts.len(), 1);
        assert!(accounts[0].1.current.is_none());
        let storage = accumulator.storage_sorted();
        let storage: Vec<_> = storage.iter().map(|(key, delta)| (key.word(), **delta)).collect();
        assert_eq!(storage, [(key, Tracked::from_parts(Word::from(5), Word::from(7)))]);
    }

    #[test]
    fn block_accumulator_drops_storage_reverted_to_original() {
        let address = Address::repeat_byte(0x57);
        let key = 1;
        let mut accumulator = BlockStateAccumulator::new();

        changes(address, None, None, slot(key, Word::from(3), Word::from(4)))
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");
        changes(address, None, None, slot(key, Word::from(4), Word::from(3)))
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");

        assert!(accumulator.is_empty());
    }

    #[test]
    fn block_accumulator_account_changes_leave_storage_alone() {
        let [a, b, c] = [0x61, 0x62, 0x63].map(Address::repeat_byte);
        let info = AccountInfo::default().with_nonce(1);
        let w = Word::from;
        let mut accumulator = BlockStateAccumulator::new();

        for address in [a, b, c] {
            changes(address, None, None, slot(1, w(3), w(4)))
                .visit(&mut accumulator)
                .expect("block accumulator is infallible");
        }
        // Deleting `b` and creating `c` change no words.
        changes(b, Some(info.clone()), None, U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");
        changes(c, None, Some(info), U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");

        let storage = accumulator.storage_sorted();
        let storage: Vec<_> =
            storage.iter().map(|(key, delta)| (key.account(), key.word(), **delta)).collect();
        let mut expected =
            [a, b, c].map(|address| (account_key(&address), 1, Tracked::from_parts(w(3), w(4))));
        expected.sort_unstable_by_key(|entry| entry.0);
        assert_eq!(storage, expected);

        // Replaying the deltas into another accumulator yields the same state.
        let mut merged = BlockStateAccumulator::new();
        accumulator.visit(&mut merged).expect("block accumulator is infallible");
        assert_eq!(merged, accumulator);
    }

    #[test]
    fn block_accumulator_keeps_account_only_and_storage_only_changes_separate() {
        let account_address = Address::repeat_byte(0x53);
        let storage_address = Address::repeat_byte(0x54);
        let key = 1;
        let original = AccountInfo::default().with_balance(Word::ONE);
        let current = AccountInfo::default().with_balance(Word::from(2));
        let mut accumulator = BlockStateAccumulator::new();

        changes(account_address, Some(original.clone()), Some(current.clone()), U256Map::default())
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");
        changes(storage_address, None, None, slot(key, Word::from(3), Word::from(4)))
            .visit(&mut accumulator)
            .expect("block accumulator is infallible");

        let accounts = accumulator.accounts_sorted();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].0, account_address);
        assert_eq!(accounts[0].1.original.as_ref(), Some(&original));
        assert_eq!(accounts[0].1.current.as_ref(), Some(&current));

        let storage = accumulator.storage_sorted();
        assert_eq!(storage.len(), 1);
        assert_eq!(storage[0].0.account(), account_key(&storage_address));
        assert_eq!(storage[0].0.word(), key);
        assert_eq!(storage[0].1.original, Word::from(3));
        assert_eq!(storage[0].1.current, Word::from(4));
    }
}
