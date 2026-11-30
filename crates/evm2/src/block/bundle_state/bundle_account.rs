use super::{AccountRevert, AccountStatus, TransitionAccount, reverts::AccountInfoRevert};
use crate::evm::AccountInfo;

/// Account information focused on creating of database changesets
/// and Reverts.
///
/// Status is needed as to know from what state we are applying the TransitionAccount.
///
/// Original account info is needed to know if there was a change.
///
/// Storage is not part of the account. It is in
/// [`BundleState::storage`](super::BundleState::storage), and the account's status says nothing
/// about it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BundleAccount {
    /// Current account information.
    pub info: Option<AccountInfo>,
    /// Original account information before modifications.
    pub original_info: Option<AccountInfo>,
    /// Account status.
    pub status: AccountStatus,
}

impl BundleAccount {
    /// Create new BundleAccount.
    pub const fn new(
        original_info: Option<AccountInfo>,
        present_info: Option<AccountInfo>,
        status: AccountStatus,
    ) -> Self {
        Self { info: present_info, original_info, status }
    }

    /// Fetch account info if it exists.
    pub fn account_info(&self) -> Option<AccountInfo> {
        self.info.clone()
    }

    /// Was this account destroyed.
    pub const fn was_destroyed(&self) -> bool {
        self.status.was_destroyed()
    }

    /// Return true of account info was changed.
    pub fn is_info_changed(&self) -> bool {
        self.info != self.original_info
    }

    /// Return true if contract was changed
    pub fn is_contract_changed(&self) -> bool {
        self.info.as_ref().map(|a| a.code_hash) != self.original_info.as_ref().map(|a| a.code_hash)
    }

    /// Revert account to previous state and return true if account can be removed.
    pub fn revert(&mut self, revert: AccountRevert) -> bool {
        self.status = revert.previous_status;

        match revert.account {
            AccountInfoRevert::DoNothing => false,
            AccountInfoRevert::DeleteIt => {
                self.info = None;
                self.original_info.is_none()
            }
            AccountInfoRevert::RevertTo(info) => {
                self.info = Some(info);
                false
            }
        }
    }

    /// Update to new state and generate AccountRevert that if applied to new state will
    /// revert it to previous state.
    ///
    /// If neither the info nor the status changes, there is no revert.
    pub fn update_and_create_revert(
        &mut self,
        transition: TransitionAccount,
    ) -> Option<AccountRevert> {
        let updated_info = transition.info;
        let updated_status = transition.status;
        let previous_status = self.status;

        let info_revert = if self.info != updated_info {
            AccountInfoRevert::RevertTo(self.info.clone().unwrap_or_default())
        } else {
            AccountInfoRevert::DoNothing
        };

        let account = match updated_status {
            AccountStatus::Changed => match previous_status {
                AccountStatus::Changed
                | AccountStatus::Loaded
                | AccountStatus::LoadedEmptyEIP161 => info_revert,
                _ => unreachable!("Invalid state transfer to Changed from {self:?}"),
            },
            AccountStatus::InMemoryChange => match previous_status {
                AccountStatus::Loaded
                | AccountStatus::InMemoryChange
                | AccountStatus::LoadedEmptyEIP161 => info_revert,
                AccountStatus::LoadedNotExisting => AccountInfoRevert::DeleteIt,
                _ => unreachable!("Invalid change to InMemoryChange from {self:?}"),
            },
            AccountStatus::Loaded
            | AccountStatus::LoadedNotExisting
            | AccountStatus::LoadedEmptyEIP161 => return None,
            AccountStatus::Destroyed => match previous_status {
                AccountStatus::InMemoryChange
                | AccountStatus::Changed
                | AccountStatus::Loaded
                | AccountStatus::LoadedEmptyEIP161 => info_revert,
                // LoadedNotExisting -> Destroyed is a noop.
                AccountStatus::LoadedNotExisting => return None,
                _ => unreachable!(
                    "Invalid transition to Destroyed account from: {self:?} to {updated_info:?} {updated_status:?}"
                ),
            },
            AccountStatus::DestroyedChanged => match previous_status {
                AccountStatus::InMemoryChange
                | AccountStatus::Changed
                | AccountStatus::Loaded
                | AccountStatus::LoadedEmptyEIP161
                | AccountStatus::DestroyedChanged => info_revert,
                // From destroyed state new account is made.
                AccountStatus::Destroyed
                | AccountStatus::DestroyedAgain
                | AccountStatus::LoadedNotExisting => AccountInfoRevert::DeleteIt,
            },
            AccountStatus::DestroyedAgain => match previous_status {
                AccountStatus::InMemoryChange
                | AccountStatus::Changed
                | AccountStatus::Loaded
                | AccountStatus::LoadedEmptyEIP161 => info_revert,
                AccountStatus::DestroyedChanged => {
                    AccountInfoRevert::RevertTo(self.info.clone().unwrap_or_default())
                }
                // Destroying an account that does not exist is a noop that only moves the status.
                AccountStatus::Destroyed
                | AccountStatus::DestroyedAgain
                | AccountStatus::LoadedNotExisting => {
                    self.status = AccountStatus::DestroyedAgain;
                    self.info = None;
                    return None;
                }
            },
        };

        self.status = updated_status;
        self.info = match updated_status {
            AccountStatus::Destroyed | AccountStatus::DestroyedAgain => None,
            _ => updated_info,
        };

        (account != AccountInfoRevert::DoNothing || previous_status != updated_status)
            .then_some(AccountRevert { account, previous_status })
    }
}
