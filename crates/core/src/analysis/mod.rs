//! Analyse du texte : du texte brut aux termes indexés.
//!
//! Pipeline appliqué à chaque token, à l'indexation comme à la requête :
//! découpage → minuscules → mots vides → racinisation → suppression des accents.

pub mod normalize;
pub mod stem;
pub mod stopwords;
pub mod tokenizer;
