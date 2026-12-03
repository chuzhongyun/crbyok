-- Adds an optional provider icon reference (`""`, `"brand:<id>"`, `"icon:<id>"`,
-- `"emoji:<glyph>"`, or `"data:image/..."`) shown in provider lists and model
-- selector group headers.
ALTER TABLE providers
    ADD COLUMN icon TEXT NOT NULL DEFAULT '';
