//! Command line definitions.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use clap_complete::Shell;

pub const LONG_VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    "\nInspired by OpenBR (Open Source Biometric Recognition), https://github.com/biometrics/openbr",
    "\nLicense GPL-3.0-or-later"
);

const AFTER: &str = "\
Examples:
  openbr status
  openbr identity create \"Ada Lovelace\" --external-id E-1001 --gallery staff
  openbr identity enroll idn_3f2a9c1d5e7b8a60 ada-1.jpg ada-2.jpg
  openbr recognize door.jpg --gallery staff
  openbr recognize lobby.mp4 --gallery staff --fps 2
  openbr recognize rtsp://camera.local/stream --gallery staff --json
  openbr review face_0c1d2e3f4a5b6c7d idn_3f2a9c1d5e7b8a60 --confirm
  openbr audit --action recognize

Exit status: 0 success, 1 error, 2 usage error, 3 openbrd not reachable.

Only process images and video you have the right to process, with the
consent or lawful basis your local privacy law requires, and have a person
review a match before acting on it.";

/// Command line client for openbrd, the face recognition service.
#[derive(Parser, Debug)]
#[command(name = "openbr", version, long_version = LONG_VERSION, about, after_long_help = AFTER)]
pub struct Cli {
    /// openbrd socket
    #[arg(long, global = true, env = "OPENBR_SOCKET", default_value = openbr_api::DEFAULT_SOCKET, value_name = "PATH")]
    pub socket: PathBuf,
    /// Print JSON (NDJSON for streams) instead of tables
    #[arg(long, global = true)]
    pub json: bool,
    /// Operator name for the audit log and reviews (default: your user name)
    #[arg(long, global = true, env = "OPENBR_OPERATOR", value_name = "NAME")]
    pub operator: Option<String>,
    /// Print shell completions and exit
    #[arg(long, value_name = "SHELL", exclusive = true)]
    pub completions: Option<Shell>,
    /// Print the man page and exit
    #[arg(long, exclusive = true)]
    pub man: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Daemon status, engine and record counts
    Status,
    /// Recommend identities for faces in an image, a video file or a stream URL
    Recognize(RecognizeArgs),
    /// Detect faces with landmarks and head pose
    Detect {
        /// Image file
        image: PathBuf,
        /// Send the path instead of uploading the file (the daemon must be able to read it)
        #[arg(long)]
        path: bool,
    },
    /// Compare the largest faces of two images
    Compare {
        /// First image
        a: PathBuf,
        /// Second image
        b: PathBuf,
    },
    /// People and subjects, and their faces
    #[command(subcommand, visible_alias = "id")]
    Identity(IdentityCmd),
    /// Stored faces
    #[command(subcommand)]
    Face(FaceCmd),
    /// Galleries (watchlists) that scope searches
    #[command(subcommand)]
    Gallery(GalleryCmd),
    /// Detector and recognizer models
    #[command(subcommand, visible_alias = "models")]
    Model(ModelCmd),
    /// Long-running jobs: video analysis, calibration, prototypes, re-embedding
    #[command(subcommand, visible_alias = "jobs")]
    Job(JobCmd),
    /// Confirm or reject a recommended identity for a face
    Review {
        /// Face id
        face: String,
        /// Identity id
        identity: String,
        /// The face is this person: link it
        #[arg(long, conflicts_with = "reject", required_unless_present = "reject")]
        confirm: bool,
        /// The face is not this person
        #[arg(long)]
        reject: bool,
        /// Note for the record
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Show the audit log
    Audit {
        /// Only entries after this sequence number
        #[arg(long)]
        after: Option<u64>,
        /// Only actions starting with this (recognize, identity., face.review, ...)
        #[arg(long)]
        action: Option<String>,
        /// Only this target id
        #[arg(long)]
        target: Option<String>,
        /// At most this many entries
        #[arg(long, default_value_t = 50)]
        limit: u64,
    },
}

#[derive(Args, Debug)]
pub struct RecognizeArgs {
    /// Image or video file, or a stream URL (rtsp://, http://, https://)
    pub input: String,
    /// Search only this gallery
    #[arg(short, long)]
    pub gallery: Option<String>,
    /// Candidates per face
    #[arg(short, default_value_t = 3)]
    pub k: usize,
    /// Treat the input as video even without a video file extension
    #[arg(long)]
    pub video: bool,
    /// Video frames per second to analyze
    #[arg(long, default_value_t = 2.0)]
    pub fps: f32,
    /// Stop a video after this many analyzed frames
    #[arg(long)]
    pub max_frames: Option<u64>,
    /// Send image paths instead of uploading (video files are always sent by path unless --upload)
    #[arg(long)]
    pub path: bool,
    /// Upload a video file instead of sending its path
    #[arg(long, conflicts_with = "path")]
    pub upload: bool,
    /// Don't store the faces for later review
    #[arg(long)]
    pub no_store: bool,
    /// Start a video job and print its id without waiting
    #[arg(long)]
    pub detach: bool,
}

#[derive(Subcommand, Debug)]
pub enum IdentityCmd {
    /// List or search identities
    Ls {
        /// Text in the name, external id or tags
        #[arg(short, long)]
        query: Option<String>,
        /// Only members of this gallery
        #[arg(short, long)]
        gallery: Option<String>,
        /// At most this many
        #[arg(long, default_value_t = 100)]
        limit: u64,
    },
    /// Create an identity
    Create {
        /// Name
        name: String,
        /// Id in another system
        #[arg(long)]
        external_id: Option<String>,
        /// Tag (repeatable)
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// Metadata KEY=VALUE (repeatable)
        #[arg(long = "meta", value_name = "KEY=VALUE")]
        meta: Vec<String>,
        /// Add to this gallery, created if missing (repeatable)
        #[arg(short, long = "gallery")]
        galleries: Vec<String>,
    },
    /// Show an identity and its faces
    Show {
        /// Identity id
        id: String,
    },
    /// Change an identity
    Update {
        /// Identity id
        id: String,
        /// New name
        #[arg(long)]
        name: Option<String>,
        /// New external id ("" clears it)
        #[arg(long)]
        external_id: Option<String>,
        /// Replace the tags (repeatable)
        #[arg(long = "tag")]
        tags: Option<Vec<String>>,
        /// Replace the metadata with these KEY=VALUE pairs (repeatable)
        #[arg(long = "meta", value_name = "KEY=VALUE")]
        meta: Option<Vec<String>>,
    },
    /// Delete an identity (its faces become unassigned)
    Rm {
        /// Identity id
        id: String,
    },
    /// Merge identities into one
    Merge {
        /// Identity to keep
        into: String,
        /// Identities to merge into it and delete
        #[arg(required = true)]
        from: Vec<String>,
    },
    /// Enroll faces from images (the largest face of each)
    Enroll {
        /// Identity id
        id: String,
        /// Images
        #[arg(required = true)]
        images: Vec<PathBuf>,
        /// Send paths instead of uploading
        #[arg(long)]
        path: bool,
        /// Enroll faces turned past the daemon's pose limits
        #[arg(long)]
        allow_turned: bool,
    },
    /// Link existing faces to an identity
    Attach {
        /// Identity id
        id: String,
        /// Face ids
        #[arg(required = true)]
        faces: Vec<String>,
    },
    /// Unlink a face from an identity
    Detach {
        /// Identity id
        id: String,
        /// Face id
        face: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum FaceCmd {
    /// List faces, newest first
    Ls {
        /// Only faces not linked to an identity (the review queue)
        #[arg(long)]
        unassigned: bool,
        /// Only faces of this identity
        #[arg(long)]
        identity: Option<String>,
        /// At most this many
        #[arg(long, default_value_t = 50)]
        limit: u64,
    },
    /// Show a face
    Show {
        /// Face id
        id: String,
    },
    /// Delete a face
    Rm {
        /// Face id
        id: String,
    },
    /// Save the aligned face crop (PNG)
    Crop {
        /// Face id
        id: String,
        /// Output file
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Save the source image or video frame
    Source {
        /// Face id
        id: String,
        /// Output file
        #[arg(short, long)]
        output: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
pub enum GalleryCmd {
    /// List galleries
    Ls,
    /// Create a gallery
    Create {
        /// Name
        name: String,
        /// Description
        #[arg(short, long, default_value = "")]
        description: String,
    },
    /// Show a gallery and its members
    Show {
        /// Gallery name or id
        gallery: String,
    },
    /// Delete a gallery (identities stay)
    Rm {
        /// Gallery name or id
        gallery: String,
    },
    /// Add identities
    Add {
        /// Gallery name or id
        gallery: String,
        /// Identity ids
        #[arg(required = true)]
        identities: Vec<String>,
    },
    /// Remove an identity
    Remove {
        /// Gallery name or id
        gallery: String,
        /// Identity id
        identity: String,
    },
    /// Change the description or set thresholds by hand
    Set {
        /// Gallery name or id
        gallery: String,
        /// Description
        #[arg(long)]
        description: Option<String>,
        /// Match threshold (cosine similarity)
        #[arg(long)]
        threshold: Option<f32>,
        /// Possible match threshold
        #[arg(long)]
        possible: Option<f32>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ModelCmd {
    /// List the models and the loaded engine
    Ls,
    /// Download the model files (pinned URLs, SHA-256 checked)
    Fetch {
        /// Models directory
        #[arg(long, default_value = "/var/lib/openbr/models")]
        dir: PathBuf,
        /// Download even if the file is already there and correct
        #[arg(long)]
        force: bool,
    },
    /// Make a model active (a new recognizer re-embeds stored faces)
    Activate {
        /// Model id
        id: String,
    },
    /// Load the active models again
    Reload,
}

#[derive(Subcommand, Debug)]
pub enum JobCmd {
    /// List jobs
    Ls {
        /// At most this many
        #[arg(long, default_value_t = 20)]
        limit: u64,
    },
    /// Show a job
    Show {
        /// Job id
        id: String,
    },
    /// Show a job's events
    Events {
        /// Job id
        id: String,
        /// Keep printing until the job ends
        #[arg(short, long)]
        follow: bool,
    },
    /// Cancel a job
    Cancel {
        /// Job id
        id: String,
    },
    /// Fit a gallery's thresholds to its labelled faces and reviews
    Calibrate {
        /// Gallery name or id
        gallery: String,
        /// False match rate to aim for
        #[arg(long, default_value_t = 0.001)]
        fmr: f32,
    },
    /// Recompute identity prototypes and flag outlier faces
    Prototypes {
        /// Only this gallery
        #[arg(short, long)]
        gallery: Option<String>,
    },
    /// Embed stored face crops with the active recognizer
    Reembed,
}
