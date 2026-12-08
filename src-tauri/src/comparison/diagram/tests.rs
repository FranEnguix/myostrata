use super::*;
use crate::comparison::testing::{project, run, Project};

fn diagram(a: &Project, b: &Project, renames: &[(&str, &str)]) -> ArchitectureDiagram {
    let comparison = run(a, b, renames);
    let first = build_diagram(
        &a.architecture,
        &b.architecture,
        &comparison,
        Perspective::Combined,
    );
    let second = build_diagram(
        &a.architecture,
        &b.architecture,
        &comparison,
        Perspective::Combined,
    );
    assert_eq!(first, second, "the diagram is deterministic");
    first
}

fn node<'d>(diagram: &'d ArchitectureDiagram, id: &str) -> &'d DiagramNode {
    diagram
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("no node {id}: {:#?}", diagram.nodes))
}

fn group<'d>(diagram: &'d ArchitectureDiagram, id: &str) -> &'d DiagramGroup {
    diagram
        .groups
        .iter()
        .find(|g| g.id == id)
        .unwrap_or_else(|| panic!("no group {id}: {:#?}", diagram.groups))
}

const MODELS: &str = "class User:\n    def __init__(self, name):\n        self.name = name\n\n    \
                      def greet(self):\n        return \"hi \" + self.name\n\n\nclass Role:\n    pass\n";

#[test]
fn combines_both_sides_and_keeps_a_definitions_of_deleted_declarations() {
    let a = project(&[
        ("app/models.py", MODELS),
        (
            "app/legacy.py",
            "from .models import Role\n\n\nclass Old(Role):\n    pass\n",
        ),
    ]);
    let entities = MODELS.replace(
        "def greet(self):\n        return \"hi \" + self.name",
        "def rename(self, name):\n        self.name = name",
    );
    let b = project(&[("app/entities.py", &entities)]);
    let diagram = diagram(&a, &b, &[("app/models.py", "app/entities.py")]);

    // A matched node shows B and remembers A.
    let user = node(&diagram, "app/entities.py#class:User");
    assert_eq!(user.base.as_deref(), Some("app/models.py#class:User"));
    assert_eq!(user.status, ChangeStatus::Modified);
    assert!(user.moved && !user.renamed);
    assert_eq!(user.former_name, None);
    assert_eq!(user.former_path.as_deref(), Some("app/models.py"));
    assert_eq!(user.former_qualified_name.as_deref(), Some("models.User"));
    assert_eq!(user.group, "module:app/entities.py#");
    let rows: Vec<(&str, ChangeStatus)> = user
        .members
        .iter()
        .map(|m| (m.id.as_str(), m.status))
        .collect();
    assert!(
        rows.contains(&("fn:rename", ChangeStatus::Added)),
        "{rows:?}"
    );
    assert!(
        rows.contains(&("constructor:__init__", ChangeStatus::Unchanged)),
        "{rows:?}"
    );
    assert_eq!(
        rows.last(),
        Some(&("fn:greet", ChangeStatus::Deleted)),
        "A's row, last"
    );
    assert_eq!(user.members_changed, 2);

    // A deleted file's declarations keep A's group, which is kept too.
    let old = node(&diagram, "app/legacy.py#class:Old");
    assert_eq!(
        (old.status, old.target.as_deref()),
        (ChangeStatus::Deleted, None)
    );
    assert_eq!(old.group, "module:app/legacy.py#");
    assert_eq!(old.parent.as_deref(), Some("app/legacy.py#"));
    let legacy = group(&diagram, "module:app/legacy.py#");
    assert_eq!(legacy.status, ChangeStatus::Deleted);
    assert_eq!(legacy.module.as_deref(), Some("app/legacy.py#"));

    // A renamed module's group is B's; A's identifier does not appear.
    assert!(diagram
        .groups
        .iter()
        .all(|g| g.id != "module:app/models.py#"));
    let module = group(&diagram, "module:app/entities.py#");
    assert_eq!(module.status, ChangeStatus::Modified);

    // A removed relationship joins diagram nodes: its paired endpoint is
    // B's node.
    let removed: Vec<(&str, &str, EdgeStatus)> = diagram
        .edges
        .iter()
        .filter(|e| e.kind == RelationshipKind::Generalization)
        .map(|e| (e.source.as_str(), e.target.as_str(), e.status))
        .collect();
    assert_eq!(
        removed,
        [(
            "app/legacy.py#class:Old",
            "app/entities.py#class:Role",
            EdgeStatus::Removed
        )]
    );
    let ids: HashSet<&str> = diagram.nodes.iter().map(|n| n.id.as_str()).collect();
    for edge in diagram.edges.iter().filter(|e| !e.external) {
        assert!(
            ids.contains(edge.source.as_str()) && ids.contains(edge.target.as_str()),
            "{edge:?}"
        );
    }
    assert_eq!(diagram.base_coverage.files, 2);
    assert_eq!(diagram.target_coverage.complete, 1);
}

#[test]
fn group_summaries_count_nested_source_once() {
    let before = "class Outer:\n    class Inner:\n        def f(self):\n            return 1\n\n\n\
                  def helper():\n    return 1\n";
    let after = before.replace("return 1", "return 2");
    let a = project(&[("pkg/shapes.py", before)]);
    let b = project(&[("pkg/shapes.py", &after)]);
    let diagram = diagram(&a, &b, &[]);
    let lines = |id: &str| node(&diagram, id).lines;
    let one = Some(LineCounts {
        added: 1,
        removed: 1,
    });
    assert_eq!(lines("pkg/shapes.py#class:Outer/class:Inner"), one);
    assert_eq!(
        lines("pkg/shapes.py#class:Outer"),
        one,
        "includes Inner's line"
    );
    assert_eq!(lines("pkg/shapes.py#fn:helper"), one);
    assert_eq!(lines("pkg/shapes.py#"), one, "the module's row");

    let summary = &group(&diagram, "module:pkg/shapes.py#").summary;
    assert_eq!(summary.modified, 4);
    // Outer (with Inner) and helper: two changed lines each way, not four.
    assert_eq!(
        summary.lines,
        Some(LineCounts {
            added: 2,
            removed: 2
        })
    );
}

#[test]
fn unchanged_member_rows_are_left_out_first_when_over_budget() {
    let classes = |changed: bool| {
        let mut text = String::new();
        for (name, fields) in [("Small", 2), ("Large", 6), ("Changed", 3)] {
            text.push_str(&format!("class {name}:\n"));
            for field in 0..fields {
                text.push_str(&format!(
                    "    f{field}: int = {}\n",
                    u8::from(changed && name == "Changed")
                ));
            }
            text.push_str("\n\n");
        }
        text
    };
    let a = project(&[("m.py", &classes(false))]);
    let b = project(&[("m.py", &classes(true))]);
    let mut diagram = diagram(&a, &b, &[]);
    assert!(!diagram.members_omitted);
    assert!(!bound_members(&mut diagram.nodes, 11), "11 rows fit");
    assert!(bound_members(&mut diagram.nodes, 6));
    let omitted = |id: &str| {
        let n = node(&diagram, id);
        (n.members_omitted, n.members.len())
    };
    assert_eq!(
        omitted("m.py#class:Large"),
        (true, 0),
        "largest unchanged first"
    );
    assert_eq!(omitted("m.py#class:Small"), (false, 2));
    assert_eq!(
        omitted("m.py#class:Changed"),
        (false, 3),
        "changed rows stay"
    );
}

#[test]
fn each_perspective_shows_its_own_side_with_stable_identifiers() {
    let a = project(&[
        ("app/models.py", MODELS),
        (
            "app/legacy.py",
            "from .models import Role\n\n\nclass Old(Role):\n    pass\n",
        ),
    ]);
    let entities = MODELS.replace(
        "def greet(self):\n        return \"hi \" + self.name",
        "def rename(self, name):\n        self.name = name",
    );
    let b = project(&[("app/entities.py", &entities)]);
    let comparison = run(&a, &b, &[("app/models.py", "app/entities.py")]);
    let view =
        |perspective| build_diagram(&a.architecture, &b.architecture, &comparison, perspective);
    let (combined, base, target) = (
        view(Perspective::Combined),
        view(Perspective::Base),
        view(Perspective::Target),
    );
    assert_eq!(base.perspective, Perspective::Base);

    // A's definitions, under the same node and group identifiers.
    let user = node(&base, "app/entities.py#class:User");
    assert_eq!(user.path, "app/models.py");
    assert_eq!(user.qualified_name, "models.User");
    assert_eq!(user.group, "module:app/entities.py#");
    let rows: Vec<&str> = user.members.iter().map(|m| m.id.as_str()).collect();
    assert!(
        rows.contains(&"fn:greet") && !rows.contains(&"fn:rename"),
        "{rows:?}"
    );
    assert_eq!(group(&base, "module:app/entities.py#").label, "models");
    assert!(base.nodes.iter().any(|n| n.id == "app/legacy.py#class:Old"));

    // B's only: no deleted declarations, members, relationships or groups.
    let user = node(&target, "app/entities.py#class:User");
    let rows: Vec<&str> = user.members.iter().map(|m| m.id.as_str()).collect();
    assert!(
        rows.contains(&"fn:rename") && !rows.contains(&"fn:greet"),
        "{rows:?}"
    );
    assert!(target
        .nodes
        .iter()
        .all(|n| n.status != ChangeStatus::Deleted));
    assert!(target.edges.iter().all(|e| e.status != EdgeStatus::Removed));
    assert!(target
        .groups
        .iter()
        .all(|g| g.status != ChangeStatus::Deleted));
    assert_eq!(group(&target, "module:app/entities.py#").label, "entities");

    // The combined view is the union of both.
    let ids = |d: &ArchitectureDiagram| -> HashSet<String> {
        d.nodes.iter().map(|n| n.id.clone()).collect()
    };
    let union: HashSet<String> = ids(&base).union(&ids(&target)).cloned().collect();
    assert_eq!(ids(&combined), union);
    assert!(combined.edges.len() >= base.edges.len().max(target.edges.len()));
}
