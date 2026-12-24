-- The few pictures that a list of known pictures knows, for the pass that looks
-- whether a page shows one.
CREATE INDEX known_images_match ON known_images (content_id) WHERE state = 'match';
