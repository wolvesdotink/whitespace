-- Whether the hub withheld every post and story that showed a matched picture
-- when the list answered. One published since is withheld as it is published.
ALTER TABLE known_images ADD COLUMN held boolean NOT NULL DEFAULT false;
CREATE INDEX known_images_unheld ON known_images (since) WHERE state = 'match' AND NOT held;
