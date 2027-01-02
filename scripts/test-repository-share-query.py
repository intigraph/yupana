#!/usr/bin/env python3
"""Private corpus controls for Bobbin's copied pointer-only release query.

# arming: agent-invoked; run before publishing the repository-pendant source.
"""

import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest
from rdflib import Dataset, Graph, Literal, Namespace, RDF, RDFS, URIRef

A = Namespace("http://aegis.gastown.local/ontology/")
CODE = Namespace(str(A) + "code/yupana/")
DOC = Namespace(str(A) + "doc/yupana/")
CHUNK = Namespace(str(A) + "chunk/yupana/")
QUERY = (Path(__file__).resolve().parents[1] / "queries/repository-share-yupana.rq").read_text()
OWL_NS = Namespace("http://www.w3.org/2002/07/owl#")
W3ID = "https://w3id.org/intigraph/"
IDEA = "https://quipu.dev/knowledge/"


def public(node):
    """The public name the release query gives an internal entity IRI."""
    text = str(node)
    for kind in ("code", "doc", "chunk"):
        prefix = f"{A}{kind}/"
        if text.startswith(prefix):
            owner, rest = text[len(prefix):].split("/", 1)
            return URIRef(f"{W3ID}{owner}/id/{kind}/{rest}")
    if text.startswith(f"{A}repo_"):
        return URIRef(f"{W3ID}{text[len(str(A)) + 5:]}/id/repo")
    if text == f"{A}repo-embedded-knowledge-databases-directive-2026-09-03":
        return URIRef(f"{W3ID}stack/id/repo-embedded-knowledge-databases-directive-2026-09-03")
    if text.startswith(IDEA) and not text.startswith(IDEA + "publication-policy/"):
        return URIRef(f"{W3ID}quipu/id/idea/{text[len(IDEA):]}")
    return node


def published(triples):
    """Rename subjects and non-class objects without former-name aliases."""
    out = set()
    for s, p, o in triples:
        new = public(s)
        obj = o if p == RDF.type or not isinstance(o, URIRef) else public(o)
        out.add((new, p, obj))
    return out


class GitHubDefaults(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location(
            "share_builder", Path(__file__).with_name("build-repository-share.py"))
        cls.builder = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.builder)

    def test_only_portable_pair_survives(self):
        expected = Graph().parse(data=self.builder.github_defaults(), format="nt")
        source = Dataset()
        root = source.default_graph
        root += expected
        subjects = set(expected.subjects(RDF.type, A.Policy))
        self.assertEqual(len(subjects), 2)
        for subject in subjects:
            root.add((subject, A.protectedDestination, Literal("fixture-owner")))
            root.add((subject, A.approval, Literal("fixture-token")))
            source.graph(URIRef("urn:quipu:private-release-policy")).add(
                (subject, A.claim, Literal("private setting")))
        root.add((URIRef("urn:other"), RDF.type, A.Policy))
        root.add((URIRef("urn:other"), A.targets, Literal("aegis:ShantytownGitHubConsent")))
        result = source.query(QUERY).graph
        self.assertEqual(set(result), set(expected))
        self.assertEqual(set(result.objects(None, A.targets)), {
            Literal("aegis:ShantytownGitHubAttribution"), Literal("aegis:ShantytownGitHubConsent")})
        for subject in subjects:
            self.assertEqual(set(result.objects(subject, A.requiresTool)),
                             {Literal("yupana"), Literal("shantytown")})
            for key, value in ((A.boundary, "action"), (A.constraintClass, "hard"),
                               (A.effect, "deny"), (A.verificationPoint, "PAG")):
                self.assertEqual(result.value(subject, key, any=False), Literal(value))
        with tempfile.TemporaryDirectory() as work:
            export = Path(work) / "export.nt"
            result.serialize(destination=export, format="nt")
            self.builder.verify_github_defaults(export)
            attribution = URIRef(self.builder.GITHUB_DEFAULT + "attribution")
            for changed in (
                result - Graph().add((attribution, RDF.type, A.Policy)),
                result + Graph().add((attribution, A.claim, Literal("local setting"))),
            ):
                changed.serialize(destination=export, format="nt")
                with self.assertRaisesRegex(ValueError, "GitHub publication defaults"):
                    self.builder.verify_github_defaults(export)

    @unittest.skipUnless(os.environ.get("QUIPU_TEST_BIN"), "native share control requires explicit test artifact")
    def test_offline_share_round_trip(self):
        with tempfile.TemporaryDirectory() as folder:
            work = Path(folder)
            (work / ".bobbin").mkdir()
            (work / ".bobbin/config.toml").write_text(f'[quipu]\nbase_ns = "{A}"\n')
            binary = os.environ["QUIPU_TEST_BIN"]
            source = Path(__file__).resolve().parents[1]
            pointer = f'<{DOC}README.md> <{A}filePath> "README.md" .'
            (work / "knowledge.ttl").write_text(self.builder.package_knowledge(source, pointer))

            def run(*args, db="producer.db"):
                return self.builder.command([binary, *args, "--db", work / db], cwd=work)

            knowledge = source / "docs/knowledge"
            # Model the external receiver vocabulary in the isolated fixture.
            (work / "receiver.ttl").write_text(f"""@prefix a: <{A}> .
                @prefix sh: <http://www.w3.org/ns/shacl#> .
                a:FixturePolicy a sh:NodeShape ; sh:targetClass a:Policy ;
                    sh:property [ sh:path a:targets ; sh:minCount 1 ; sh:maxCount 1 ] ;
                    sh:property [ sh:path a:protectedDestination ; sh:maxCount 0 ] .
                a:FixtureIdea a sh:NodeShape ; sh:targetClass a:Concept .
                a:FixtureDecision a sh:NodeShape ; sh:targetClass a:DecisionRecord .""")
            run("shapes", "load", "receiver", "receiver.ttl")
            run("shapes", "load", "repository-knowledge", knowledge / "repository-knowledge.shapes.ttl")
            self.builder.register_queries(binary, work / "producer.db",
                                          json.loads((knowledge / "stored-queries.json").read_text()))
            (work / "scrub.ttl").write_text(f"""@prefix a: <{A}> .
                <urn:fixture:scrub> a a:InternalIdentifierPattern ;
                    <http://www.w3.org/2000/01/rdf-schema#label> "Private test identities" ;
                    a:regex "fixture-(owner|token)" ; a:enforcementTier "block" .
                <{self.builder.GITHUB_DEFAULT}attribution> a:protectedDestination "fixture-owner" .
                <{self.builder.GITHUB_DEFAULT}consent> a:approval "fixture-token" .""")
            run("knot", "scrub.ttl", "--graph", "urn:quipu:private-release-policy")
            run("validate", "--shapes", knowledge / "repository-knowledge.shapes.ttl", "--data", "knowledge.ttl")
            run("knot", "knowledge.ttl")
            run("share", "--construct", QUERY, "--turtle", "--output", "share")
            export = work / "share/export.nt"
            self.builder.verify_github_defaults(export)
            self.assertIn(f'<{W3ID}yupana/id/doc/README.md> <{A}filePath> "README.md"', export.read_text())
            run("shapes", "load", "repository-share", "share/shapes.ttl", db="receiver.db")
            imported = json.loads(run("import", "share", db="receiver.db"))
            self.assertEqual(imported["outcome"], "staged", imported)
            self.assertEqual(imported["triples"]["quarantined"], 0)
            self.assertTrue(imported["promotion"]["eligible"])
            run("import", "promote", imported["share_id"], db="receiver.db")
            rows = run("query", f"""PREFIX a: <{A}>
                SELECT ?target WHERE {{
                  ?policy a a:Policy ; a:targets ?target ; a:boundary "action" ;
                    a:requiresTool "yupana", "shantytown" ; a:constraintClass "hard" ;
                    a:effect "deny" ; a:verificationPoint "PAG" .
                  FILTER NOT EXISTS {{ ?policy a:protectedDestination ?owner }}
                }}""", db="receiver.db")
            self.assertIn("ShantytownGitHubAttribution", rows)
            self.assertIn("ShantytownGitHubConsent", rows)
            self.assertRegex(rows, r"2 results\s*$")


class RepositoryQuery(unittest.TestCase):
    def test_pointer_corpus_and_private_boundaries(self):
        source = Graph()
        doc, chunk = DOC["README.md"], CHUNK["README.md#C1"]
        expected = {
            (doc, RDF.type, A.Document),
            (doc, A.filePath, Literal("README.md")),
            (chunk, RDF.type, A.Chunk),
            (chunk, A.inDocument, doc),
            (chunk, A.chunkOrder, Literal(0)),
            (chunk, A.mentions, Literal("Store")),
            (CODE["store.rs"], A.filePath, Literal("src/store.rs")),
        }
        for triple in expected:
            source.add(triple)
        blocked = {
            (chunk, A.content, Literal("body must not be exported")),
            (chunk, A.startLine, Literal(1)),
            (chunk, A.endLine, Literal(30)),
            (chunk, A.mentions, URIRef("https://example.org/resolved")),
            (DOC["private"], RDFS.label, Literal("aegis-private123")),
            (DOC["private"], RDF.type, A.Document),
            (URIRef(str(A) + "doc/other/README.md"), A.filePath, Literal("foreign")),
            (URIRef("urn:quipu:memory:private"), RDFS.label, Literal("memory")),
        }
        for triple in blocked:
            source.add(triple)
        result = set(source.query(QUERY).graph)
        self.assertEqual(result, published(expected))

    def test_ideas_and_sssom_records_survive_without_identity_knots(self):
        source = Graph()
        S = Namespace("https://w3id.org/sssom/")
        OWL = Namespace("http://www.w3.org/2002/07/owl#")
        record = URIRef("https://example.org/fixture/mapping")
        pointer = DOC["guide.md#idea"]
        other = URIRef("https://example.org/other/idea")
        expected = {
            (pointer, RDF.type, A.Concept),
            (pointer, RDFS.comment, Literal("Curated high-level idea")),
            (pointer, A.reviewAfter, Literal("2026-11-01T00:00:00Z")),
            (record, RDF.type, OWL.Axiom),
            (record, S.subject_id, pointer),
            (record, S.object_id, other),
            (record, S.predicate_id, URIRef("http://www.w3.org/2004/02/skos/core#closeMatch")),
            (record, S.mapping_justification, URIRef("https://w3id.org/semapv/vocab/LexicalMatching")),
        }
        for triple in expected:
            source.add(triple)
        source.add((pointer, OWL.sameAs, other))
        self.assertEqual(set(source.query(QUERY).graph), published(expected))

    def test_empty_is_empty_with_populated_positive(self):
        self.assertEqual(len(Graph().query(QUERY).graph), 0)
        source = Graph()
        triple = (DOC["README.md"], A.filePath, Literal("README.md"))
        source.add(triple)
        self.assertEqual(set(source.query(QUERY).graph), published({triple}))


    def test_public_policy_catalogue_survives_and_private_policy_does_not(self):
        POLICY = "https://quipu.dev/knowledge/publication-policy/"
        public = Graph()
        for name in ("access-tokens", "private-keys", "user-directories", "demo-private-domain"):
            rule = URIRef(POLICY + name)
            public.add((rule, RDF.type, A.InternalIdentifierPattern))
            public.add((rule, RDFS.label, Literal(name + " label")))
            public.add((rule, A.regex, Literal(name + "-pattern")))
            public.add((rule, A.enforcementTier, Literal("block")))
        rules = set(public.subjects(RDF.type, A.InternalIdentifierPattern))
        source = Dataset(default_union=True)
        for triple in public:
            source.add(triple)
        shadowed = URIRef(POLICY + "private-keys")
        private = source.graph(URIRef("urn:quipu:private-release-policy"))
        # A private rule, and a private regex attached to a public rule IRI.
        private.add((URIRef(POLICY + "internal-hosts"), RDF.type, A.InternalIdentifierPattern))
        private.add((URIRef(POLICY + "internal-hosts"), A.regex, Literal("corp[.]internal")))
        private.add((shadowed, A.regex, Literal("secret-host-name")))
        # A public rule IRI cannot carry an unreviewed predicate.
        source.add((URIRef(POLICY + "access-tokens"), RDFS.comment, Literal("extra")))
        result = set(source.query(QUERY).graph)
        expected = {
            t for t in public
            if t[0] != shadowed and t[1] in (RDF.type, RDFS.label, A.regex, A.enforcementTier)
        }
        self.assertEqual(result, expected)
        self.assertEqual(
            {s for s, _, _ in result}, rules - {shadowed}
        )
        self.assertFalse(any("secret-host-name" in str(o) or "corp" in str(o) for _, _, o in result))

    def test_public_names_are_the_same_in_every_repository(self):
        # Internal entity names never ship; a reference into another
        # repository lands on the name that repository's pendant publishes.
        source = Graph()
        foreign = URIRef(str(A) + "doc/quipu/README.md")
        own = URIRef(str(A) + "doc/yupana/README.md")
        literal = Literal(str(A) + "doc/yupana/not-an-identity")
        source.add((own, RDF.type, A.Document))
        source.add((own, RDFS.seeAlso, foreign))
        source.add((own, A.mentions, literal))
        result = set(source.query(QUERY).graph)
        new = URIRef(W3ID + "yupana/id/doc/README.md")
        self.assertIn((new, RDF.type, A.Document), result)
        self.assertIn((new, RDFS.seeAlso, URIRef(W3ID + "quipu/id/doc/README.md")), result)
        self.assertIn((new, A.mentions, literal), result)
        self.assertNotIn((new, OWL_NS.sameAs, own), result)
        for s, p, o in result:
            self.assertFalse(str(s).startswith(str(A)), s)
            if p not in (OWL_NS.sameAs, RDF.type) and isinstance(o, URIRef):
                self.assertFalse(str(o).startswith(str(A)), o)

    def test_build_refuses_every_former_name_alias(self):
        spec = importlib.util.spec_from_file_location(
            "share_builder", Path(__file__).resolve().parents[1] / "scripts/build-repository-share.py")
        builder = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(builder)
        own = URIRef(str(A) + "doc/yupana/README.md")
        source = Graph()
        source.add((own, RDF.type, A.Document))
        source.add((own, A.filePath, Literal("README.md")))
        new = "https://w3id.org/intigraph/yupana/id/doc/README.md"
        same = "<http://www.w3.org/2002/07/owl#sameAs>"
        with tempfile.TemporaryDirectory() as work:
            export = Path(work) / "export.nt"
            result = source.query(QUERY).graph
            self.assertFalse(any(p == OWL_NS.sameAs for _, p, _ in result))
            export.write_bytes(result.serialize(format="nt", encoding="utf-8"))
            self.assertEqual(builder.verify_public_names(export), 1)
            refused = {
                "exact former name": f"<{new}> {same} <{own}> .",
                "arbitrary": f"<{new}> {same} <https://example.org/other> .",
                "mismatched path": f"<{new}> {same} <{A}doc/yupana/OTHER.md> .",
                "other repository": f"<{new}> {same} <{A}doc/quipu/README.md> .",
                "reverse": f"<{own}> {same} <{new}> .",
                "public to public": f"<{new}> {same} <https://w3id.org/intigraph/quipu/id/doc/README.md> .",
                "second link": f"<{new}> {same} <{own}> .\n<{new}> {same} <{own}> .",
            }
            for name, line in refused.items():
                with self.subTest(name=name):
                    export.write_text(line + "\n")
                    with self.assertRaises(ValueError):
                        builder.verify_public_names(export)

if __name__ == "__main__":
    unittest.main()
