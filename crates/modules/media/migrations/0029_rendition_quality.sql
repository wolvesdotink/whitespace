-- Smaller versions of videos hold a quality from now on (RECIPE in
-- src/store/renditions.rs). Jobs under way go on with that, as the same jobs:
-- a second row of their videos would leave the first one waiting for ever.
-- What is finished keeps its versions, and the name of what made them.
UPDATE media.renditions SET recipe = 'h264 r2' WHERE state = 'working';
