//! Cœur d'Epistola : modèles, classement, recherche et traitement du contenu.
//!
//! Cette bibliothèque ne dépend ni de GTK, ni de Tokio, ni de SQLite, pour
//! rester réutilisable par une future version Android.

pub mod breach;
pub mod danger;
pub mod classify;
pub mod compose;
pub mod html;
pub mod ics;
pub mod media;
pub mod mime;
pub mod model;
pub mod parcel;
pub mod query;
pub mod rich;
pub mod signature;
pub mod text;
pub mod unsubscribe;

pub use model::*;
pub use signature::Signature;
