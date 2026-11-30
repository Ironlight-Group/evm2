use super::{AccountStatus, PlainStateReverts, changes::PlainStorageRevert};
use crate::{
    evm::AccountInfo,
    storage_key::{AccountKeyMap, WordIndexMap},
};
use alloc::vec::Vec;
use alloy_primitives::{Address, U256};
use core::{
    cmp::Ordering,
    ops::{Deref, DerefMut},
};

/// Reverts of one transition (a block): what undoes its account and storage changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BlockReverts {
    /// Account reverts, unique by address and **not** sorted.
    pub accounts: Vec<(Address, AccountRevert)>,
    /// The value each changed word had before the transition, keyed by account, then word.
    pub storage: AccountKeyMap<WordIndexMap<U256>>,
}

impl BlockReverts {
    /// The approximate size of changes needed to store these reverts: one per account revert and
    /// one per word.
    pub fn size_hint(&self) -> usize {
        self.accounts.len() + self.storage.values().map(WordIndexMap::len).sum::<usize>()
    }

    /// Returns `true` if the transition changed nothing.
    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty() && self.storage.is_empty()
    }

    /// Compare two reverts, ignoring the order of account reverts.
    pub fn content_eq(&self, other: &Self) -> bool {
        if self.accounts.len() != other.accounts.len() || self.storage != other.storage {
            return false;
        }
        let mut this = self.accounts.clone();
        let mut other = other.accounts.clone();
        this.sort();
        other.sort();
        this == other
    }
}

/// Contains reverts of multiple account in multiple transitions (Transitions as a block).
#[derive(Clone, Debug, Default, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Reverts(Vec<BlockReverts>);

impl Deref for Reverts {
    type Target = Vec<BlockReverts>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Reverts {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Reverts {
    /// Creates new reverts.
    pub const fn new(reverts: Vec<BlockReverts>) -> Self {
        Self(reverts)
    }

    /// Sorts account inside transition by their address.
    pub fn sort(&mut self) {
        for revert in &mut self.0 {
            revert.accounts.sort_by_key(|(address, _)| *address);
        }
    }

    /// Extends reverts with other reverts.
    pub fn extend(&mut self, other: Reverts) {
        self.0.extend(other.0);
    }

    /// Generates a [`PlainStateReverts`].
    ///
    /// Accounts keep the order of the reverts. Storage is sorted by account.
    pub fn to_plain_state_reverts(&self) -> PlainStateReverts {
        let mut state_reverts = PlainStateReverts::with_capacity(self.0.len());
        for reverts in &self.0 {
            // Pessimistically pre-allocate assuming _all_ accounts changed.
            let mut accounts = Vec::with_capacity(reverts.accounts.len());
            for (address, revert_account) in &reverts.accounts {
                match &revert_account.account {
                    AccountInfoRevert::RevertTo(acc) => {
                        // Cloning is cheap, because account info has 3 small
                        // fields and a Bytes
                        accounts.push((*address, Some(acc.clone())))
                    }
                    AccountInfoRevert::DeleteIt => accounts.push((*address, None)),
                    AccountInfoRevert::DoNothing => (),
                }
            }
            let mut storage = reverts
                .storage
                .iter()
                .map(|(account, words)| PlainStorageRevert {
                    account: *account,
                    storage_revert: words.iter().map(|(word, value)| (*word, *value)).collect(),
                })
                .collect::<Vec<_>>();
            storage.sort_unstable_by_key(|revert: &PlainStorageRevert| revert.account);
            state_reverts.accounts.push(accounts);
            state_reverts.storage.push(storage);
        }
        state_reverts
    }

    /// Compare two Reverts instances, ignoring the order of elements
    pub fn content_eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self.0.iter().zip(other.0.iter()).all(|(this, other)| this.content_eq(other))
    }
}

impl PartialEq for Reverts {
    fn eq(&self, other: &Self) -> bool {
        self.content_eq(other)
    }
}

/// Assumption is that Revert can return full state from any future state to any past state.
///
/// # Note
/// It is created when new account state is applied to old account state.
///
/// And it is used to revert new account state to the old account state.
///
/// [`AccountRevert`] is structured in this way as we need to save it inside database.
///
/// And we need to be able to read it from database.
///
/// It covers account information only. Storage reverts are in [`BlockReverts::storage`].
#[derive(Clone, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AccountRevert {
    /// Account information revert.
    pub account: AccountInfoRevert,
    /// Previous account status before the change.
    pub previous_status: AccountStatus,
}

/// Depending on previous state of account info this
/// will tell us what to do on revert.
#[derive(Clone, Default, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AccountInfoRevert {
    #[default]
    /// Nothing changed
    DoNothing,
    /// Account was created and on revert we need to remove it with all storage.
    DeleteIt,
    /// Account was changed and on revert we need to put old state.
    RevertTo(AccountInfo),
}

impl PartialOrd for AccountInfoRevert {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Orders by variant (`DoNothing`, `DeleteIt`, `RevertTo`), then by the [`AccountInfo`] fields that
/// its `Eq` compares.
impl Ord for AccountInfoRevert {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::RevertTo(a), Self::RevertTo(b)) => {
                let order = a
                    .balance
                    .cmp(&b.balance)
                    .then_with(|| a.nonce.cmp(&b.nonce))
                    .then_with(|| a.code_hash.cmp(&b.code_hash));
                #[cfg(feature = "account-ext")]
                let order = order.then_with(|| a.extension.as_ref().cmp(b.extension.as_ref()));
                order
            }
            (Self::DoNothing, Self::DoNothing) | (Self::DeleteIt, Self::DeleteIt) => {
                Ordering::Equal
            }
            (Self::DoNothing, _) | (Self::DeleteIt, Self::RevertTo(_)) => Ordering::Less,
            (_, Self::DoNothing) | (Self::RevertTo(_), Self::DeleteIt) => Ordering::Greater,
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::storage_key::AccountKey;
    use alloc::vec;

    #[test]
    fn content_eq_ignores_order_of_same_address() {
        let address = Address::with_last_byte(1);
        let do_nothing = AccountRevert::default();
        let delete_it =
            AccountRevert { account: AccountInfoRevert::DeleteIt, ..Default::default() };
        let a = Reverts::new(vec![BlockReverts {
            accounts: vec![(address, do_nothing.clone()), (address, delete_it.clone())],
            ..Default::default()
        }]);
        let b = Reverts::new(vec![BlockReverts {
            accounts: vec![(address, delete_it), (address, do_nothing)],
            ..Default::default()
        }]);
        assert_eq!(a, b);
    }

    #[test]
    fn storage_reverts_are_keyed_by_account_then_word() {
        let (first, second) = (AccountKey::with_last_byte(1), AccountKey::with_last_byte(2));
        let words = |value: u64| WordIndexMap::from_iter([(U256::from(7), U256::from(value))]);
        let reverts = Reverts::new(vec![BlockReverts {
            accounts: vec![],
            storage: AccountKeyMap::from_iter([(second, words(2)), (first, words(1))]),
        }]);
        assert_eq!(
            reverts.to_plain_state_reverts().storage,
            vec![vec![
                PlainStorageRevert {
                    account: first,
                    storage_revert: vec![(U256::from(7), U256::from(1))]
                },
                PlainStorageRevert {
                    account: second,
                    storage_revert: vec![(U256::from(7), U256::from(2))]
                },
            ]]
        );
    }
}
