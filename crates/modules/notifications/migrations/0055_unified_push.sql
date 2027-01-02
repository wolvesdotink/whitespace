-- A phone whose owner picked a distributor is a target too (UnifiedPush).
ALTER TABLE push_targets DROP CONSTRAINT push_targets_kind_check;
ALTER TABLE push_targets ADD CONSTRAINT push_targets_kind_check
    CHECK (kind IN ('web', 'apple', 'google', 'unified_push'));
