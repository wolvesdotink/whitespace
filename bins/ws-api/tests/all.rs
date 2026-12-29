//! The integration tests of `ws-api`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod activity;
mod advertising_marks;
mod appeals;
mod area_removals;
mod client_core;
mod clock;
mod collaborations;
mod comments;
mod cors;
mod deletion;
mod device_content;
mod export;
mod hosted;
mod image_stories;
mod kept_posts;
mod kept_removals;
mod known_images;
mod legal;
mod load;
mod media;
mod message_reports;
mod metering;
mod openapi;
mod organisation_accounts;
mod organisation_reports;
mod organisation_root_key;
mod pictures;
mod posts;
mod process;
mod profile_reports;
mod profiles;
mod races;
mod rate_limit;
mod readers;
mod relay;
mod request_reports;
mod router;
mod shared_drafts;
mod signed;
mod silence;
mod social;
mod staff;
mod stories;
mod story_reports;
mod suspension;
mod topic_removals;
mod transparency;
mod upgrade;
mod video_posts;
mod viewer;
mod way_back;
