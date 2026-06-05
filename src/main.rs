use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::{AnnotationSubject, AnnotationValue, Component, RcStr};
use horned_owl::ontology::set::SetOntology;
use horned_owl::vocab::RDFS;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;

// OBO annotation IRIs
const OWL_DEPRECATED: &str = "http://www.w3.org/2002/07/owl#deprecated";
const TERM_REPLACED_BY: &str = "http://purl.obolibrary.org/obo/IAO_0100001";
const HAS_ALTERNATIVE_ID: &str = "http://www.geneontology.org/formats/oboInOwl#hasAlternativeId";
const CONSIDER: &str = "http://www.geneontology.org/formats/oboInOwl#consider";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let hpo_path = "/Users/robin/GIT/human-phenotype-ontology/src/ontology/hp-edit.owl";
    let file = File::open(hpo_path)?;
    let reader = BufReader::new(file);
    println!("Reading {hpo_path}");
    let (ontology, _prefixes): (SetOntology<RcStr>, _) =
        read(reader, ParserConfiguration::default())?;

    println!("Successfully ingested ontology.");
    let mut classes: HashSet<String> = HashSet::new();
    for ac in ontology.iter() {
        if let Component::DeclareClass(dc) = &ac.component {
            classes.insert(dc.0.0.as_ref().to_string());
        }
    }
    println!("Found {} OWL classes to validate.", classes.len());

    // 3. Collect all class IRIs that have an rdfs:label annotation
    let label_iri = RDFS::Label.as_ref().to_string();
    let mut labelled: HashSet<String> = HashSet::new();
    for ac in ontology.iter() {
        if let Component::AnnotationAssertion(aa) = &ac.component {
            // Check the annotation property is rdfs:label
            if aa.ann.ap.0.as_ref() == label_iri {
                // Subject must be an IRI (not anonymous)
                if let AnnotationSubject::IRI(iri) = &aa.subject {
                    labelled.insert(iri.as_ref().to_string());
                }
            }
        }
    }

    // 4. Q/C: find classes missing labels
    let mut missing_labels_count = 0;
    for class_iri in &classes {
        if !labelled.contains(class_iri) {
            missing_labels_count += 1;
            println!("[QC_WARN] Class missing rdfs:label: {}", class_iri);
        }
    }

    // 5. Final Report
    println!("\n--- Q/C Report Summary ---");
    if missing_labels_count == 0 {
        println!("PASSED: Every class has an rdfs:label.");
    } else {
        println!(
            "FAILED: {} classes missing rdfs:label.",
            missing_labels_count
        );
    }

    // 1. Collect deprecated classes
    let mut deprecated: HashSet<String> = HashSet::new();
    // Map from deprecated IRI -> replacement IRI
    let mut replaced_by: HashMap<String, String> = HashMap::new();
    let mut consider: HashMap<String, HashSet<String>> = HashMap::new();

    // Map from class IRI -> set of alternative IDs it declares
    let mut alternative_ids: HashMap<String, HashSet<String>> = HashMap::new();

    for ac in ontology.iter() {
        if let Component::AnnotationAssertion(aa) = &ac.component {
            let prop = aa.ann.ap.0.as_ref();
            let AnnotationSubject::IRI(subject_iri) = &aa.subject else {
                continue;
            };
            let subject = subject_iri.as_ref().to_string();

            match prop {
                p if p == OWL_DEPRECATED => {
                    // Value is a literal "true"^^xsd:boolean
                    if let AnnotationValue::Literal(lit) = &aa.ann.av {
                        if lit.literal() == "true" {
                            deprecated.insert(subject);
                        }
                    }
                }
                p if p == TERM_REPLACED_BY => {
                    if let AnnotationValue::Literal(lit) = &aa.ann.av {
                        replaced_by.insert(subject, lit.literal().to_string());
                    }
                }
                p if p == HAS_ALTERNATIVE_ID => {
                    if let AnnotationValue::Literal(lit) = &aa.ann.av {
                        alternative_ids
                            .entry(subject)
                            .or_default()
                            .insert(lit.literal().to_string());
                    }
                }
                p if p == CONSIDER => {
                    if let AnnotationValue::Literal(lit) = &aa.ann.av {
                        consider
                            .entry(subject)
                            .or_default()
                            .insert(lit.literal().to_string());
                    }
                }
                _ => {}
            }
        }
    }

    println!("Found {} deprecated classes.", deprecated.len());
    let mut errors: Vec<String> = Vec::new();

    for dep_iri in &deprecated {
        let dep_id = iri_to_obo_id(dep_iri); // e.g. "HP:0001226"
        let has_replaced_by = replaced_by.contains_key(dep_iri);
        let has_consider = consider
            .get(dep_iri)
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        if !has_replaced_by && !has_consider {
            errors.push(format!(
                "[QC_WARN] Deprecated class has neither term_replaced_by nor consider: {}",
                dep_id
            ));
            continue;
        }
        if let Some(replacement_id) = replaced_by.get(dep_iri) {
            let replacement_iri = obo_id_to_iri(replacement_id);
            let has_alt_id = alternative_ids
                .get(&replacement_iri)
                .map(|ids| ids.contains(&dep_id))
                .unwrap_or(false);
            if !has_alt_id {
                errors.push(format!(
                "[QC_WARN] term_replaced_by target {} missing alternative_id {} (deprecated: {})",
                replacement_id, dep_id, dep_id
            ));
            }
        }
        /* 
        if let Some(consider_ids) = consider.get(dep_iri) {
            for consider_id in consider_ids {
                let consider_iri = obo_id_to_iri(consider_id);
                let has_alt_id = alternative_ids
                    .get(&consider_iri)
                    .map(|ids| ids.contains(&dep_id))
                    .unwrap_or(false);
                if !has_alt_id {
                    errors.push(format!(
                        "[QC_WARN] consider target {} missing alternative_id {} (deprecated: {})",
                        consider_id, dep_id, dep_id
                    ));
                }
            }
        }*/
    }

    // 3. Report
    println!("\n--- Q/C Report Summary ---");
    if errors.is_empty() {
        println!(
            "PASSED: All deprecated classes have term_replaced_by and corresponding alternative_ids."
        );
    } else {
        for e in &errors {
            println!("{}", e);
        }
        println!("\nFAILED: {} QC errors found.", errors.len());
    }

    Ok(())
}

/// Converts an OBO IRI like "http://purl.obolibrary.org/obo/HP_0000123"
/// to an OBO ID like "HP:0000123"
fn iri_to_obo_id(iri: &str) -> String {
    iri.rsplit('/').next().unwrap_or(iri).replace('_', ":")
}

/// Converts an OBO ID like "HP:0000123" to an IRI like
/// "http://purl.obolibrary.org/obo/HP_0000123"
fn obo_id_to_iri(obo_id: &str) -> String {
    format!(
        "http://purl.obolibrary.org/obo/{}",
        obo_id.replace(':', "_")
    )
}
