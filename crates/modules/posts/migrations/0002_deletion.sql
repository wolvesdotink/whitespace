-- Account deletion: the handler of identity.account_deleted removes
-- every row of the deleted account, and the account export reads them all,
-- deleted posts too. posts_by_account_seq covers the posts that are not
-- deleted. This index covers the deleted ones, so both read an account's
-- rows in bounded pages, each through an index of its own. It leaves the
-- plans of the list pages, which read only posts that are not deleted,
-- as they were.
CREATE INDEX posts_deleted_by_account_seq ON posts (account, seq) WHERE deleted;
