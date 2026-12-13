//! Search-based navigation for fastedit: an index of every definition in
//! the project, by name, for instant go-to-def and workspace symbols before
//! (or without) a language server.
//!
//! - [`extract`] reads one file as the editor's loader does and lists its
//!   definitions with [`fe_syntax::symbols`], as [`FileSymbols`].
//! - [`extract_chunks`] reads one file the same way and cuts it into
//!   searchable [`Chunk`]s: a definition with its doc comment, long ones
//!   windowed, the file's header and each markdown section, with the
//!   [`terms`] of each field.
//! - [`terms`] turns code or a plain-language question into the same search
//!   words: identifiers split, plurals and verb endings folded, question
//!   words dropped.
//! - [`build_chunks`] and [`extract_all_chunks`] are [`build`] and
//!   [`extract_all`] for chunks, on the same pipeline. A session using both
//!   navigation and Ask parses a file twice, a known cost.
//! - [`SymbolIndex`] holds them compactly, finds a name's definitions by a
//!   hash lookup ([`SymbolIndex::definitions`]) and fuzzy-matches names
//!   ([`SymbolIndex::fuzzy`]).
//! - [`build`] walks the project as its tree shows it
//!   ([`fe_project::FinderIndex::walk`]) and extracts files on worker
//!   threads, handing batches to a sink that extends an index.
//! - [`SymbolIndex::plan`] keeps it current from watcher batches, naming
//!   the files to extract again ([`extract_all`]) for
//!   [`SymbolIndex::update`].
//! - [`CodeIndex`] holds every chunk by its search words and ranks them
//!   for a question with BM25F ([`CodeIndex::search`]), built with
//!   [`build_chunks`] and kept current as [`SymbolIndex`] is, through the
//!   same file-set upkeep.
//! - [`NavigationProvider`] is the seam navigation answers come through:
//!   by search here, precisely from a language server elsewhere.
//!   [`Navigation`] routes each request to the best provider ready for its
//!   language.
//! - [`SearchNavigation`] answers go-to-definition and workspace symbols
//!   from a [`SymbolIndex`], with a capped text search while it's
//!   incomplete, and finds references by a word search of the project,
//!   dropping the hits a parse puts in comments and strings.
//! - [`ScipIndex`] decodes a SCIP index (`index.scip`) into each file's
//!   occurrences and each symbol's definition and reference sites, for
//!   exact answers with no language server running.
//! - [`ScipNavigation`] answers go-to-definition, references and workspace
//!   symbols exactly from a [`ScipIndex`], checking each site against the
//!   file's current text, so a stale index falls through to search.
//!
//! Like [`fe_project::search`], nothing here owns an executor: the caller
//! runs [`build`] on a background thread of its own, and the workers are
//! scoped to that call.
//!
//! This crate must never depend on GPUI.

mod build;
mod chunks;
mod code_index;
mod extract;
mod file_set;
mod index;
pub mod l10n;
mod postings;
mod provider;
mod references;
mod scip;
mod scip_provider;
mod search;
pub mod terms;

pub use build::{
    BuildOptions, BuildSummary, Extracted, ExtractedChunks, MAX_BATCH_FILES, SkipCounts, build,
    build_chunks, extract_all, extract_all_chunks,
};
pub use chunks::{Chunk, ChunkKind, ChunkWords, FileChunks, MAX_FILE_CHUNKS, extract_chunks};
pub use code_index::{CodeHit, CodeIndex, CodeIndexStats, SearchOptions};
pub use extract::{FileSymbols, Skipped, Symbol, extract};
pub use fe_syntax::OutlineKind;
pub use file_set::Reindex;
pub use index::{IndexStats, SymbolIndex, SymbolMatch, SymbolRef};
pub use provider::{
    Answer, Definition, Definitions, FileReferences, Location, NavError, NavRequest, Navigation,
    NavigationProvider, Precision, Readiness, Reference, ReferencesSummary, Related, Tier,
    WorkspaceSymbol,
};
pub use references::ReferenceOptions;
pub use scip::{ScipEncoding, ScipError, ScipIndex, ScipOccurrence, ScipSite, ScipSymbolInfo};
pub use scip_provider::ScipNavigation;
pub use search::{SearchNavigation, SearchStats};
