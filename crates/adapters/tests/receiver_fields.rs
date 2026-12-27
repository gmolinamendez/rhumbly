#![forbid(unsafe_code)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{ExtractionStatus, Language};

fn assert_receiver_types(language: Language, source: &str, expected: &[(&str, Option<&str>)]) {
    let extraction = extractor_for(language).extract(source.as_bytes(), &ExtractLimits::default());
    assert!(extraction.is_ok(), "{extraction:?}");
    let Ok(extraction) = extraction else { return };
    assert_eq!(extraction.status, ExtractionStatus::Ok);
    for &(name, receiver_type) in expected {
        let mut calls = extraction
            .references
            .iter()
            .filter(|site| site.name == name);
        let hint = calls.next().map(|site| site.receiver_type.as_deref());
        assert!(calls.next().is_none(), "duplicate call {name}");
        assert_eq!(hint, Some(receiver_type), "{name}");
    }
}

#[test]
fn typescript_uses_the_declared_instance_field_type() {
    assert_receiver_types(
        Language::TypeScript,
        r"
        class Controller {
            service: Service;
            run() { this.service.load(); }
        }
        ",
        &[("load", Some("Service"))],
    );
}

#[test]
fn typescript_uses_the_constructor_parameter_property_type() {
    assert_receiver_types(
        Language::TypeScript,
        r"
        class Controller {
            constructor(private readonly service: Service) {}
            run() { this.service.load(); }
        }
        ",
        &[("load", Some("Service"))],
    );
}

#[test]
fn javascript_uses_the_instance_field_constructor_type() {
    assert_receiver_types(
        Language::JavaScript,
        r"
        class Controller {
            service = new Service();
            run() { this.service.load(); }
        }
        ",
        &[("load", Some("Service"))],
    );
}

#[test]
fn python_uses_the_type_of_the_constructor_argument_assigned_to_self() {
    assert_receiver_types(
        Language::Python,
        r"
class Controller:
    def __init__(self, service: Service):
        self.service = service

    def run(self):
        self.service.load()
",
        &[("load", Some("Service"))],
    );
}

#[test]
fn python_drops_constructor_field_narrowing_after_an_opaque_write() {
    assert_receiver_types(
        Language::Python,
        r"
class Controller:
    def __init__(self, service: Service):
        self.service = service

    def run(self):
        self.service.before()
        self.service = factory()
        self.service.after()
",
        &[("before", Some("Service")), ("after", None)],
    );
}

#[test]
fn go_uses_the_struct_field_type_of_a_method_receiver() {
    assert_receiver_types(
        Language::Go,
        r"
package app

type Repo struct {}
type Service struct { repo *Repo }

func (s *Service) Run() {
    s.repo.Fetch()
}
",
        &[("Fetch", Some("Repo"))],
    );
}

#[test]
fn go_follows_multiple_same_file_struct_fields() {
    assert_receiver_types(
        Language::Go,
        r"
package app

type Repo struct {}
type Service struct { repo *Repo }
type Controller struct { service Service }

func (c *Controller) Run() {
    c.service.repo.Fetch()
}
",
        &[("Fetch", Some("Repo"))],
    );
}

#[test]
fn javascript_uses_a_unique_straight_line_constructor_assignment() {
    assert_receiver_types(
        Language::JavaScript,
        r"
        class Controller {
            constructor() { this.service = new Service(); }
            run() { this.service.load(); }
        }
        ",
        &[("load", Some("Service"))],
    );
}
