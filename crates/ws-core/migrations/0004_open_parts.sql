-- The closed parts of the product that a program's settings open, by the names
-- of the settings. src/programs.rs writes and reads them. This runs with
-- search_path set to ws_core.
ALTER TABLE programs
    -- NULL: the program is from before this column and has not started since.
    ADD COLUMN open_parts text[];
