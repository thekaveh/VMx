PYTHON ?= python3

.PHONY: help docs-build docs-check docs-number docs-serve docs-wiki

help:
	@printf '%s\n' \
		'docs-build   Generate site/wiki inputs and build the MkDocs site' \
		'docs-check   Run the full three-surface docs gate' \
		'docs-number  Renumber the section headings of every docs page' \
		'docs-serve   Generate and serve the MkDocs site locally' \
		'docs-wiki    Generate and dry-run the GitHub wiki sync'

docs-build:
	$(PYTHON) -m scripts.docs.build_docs --site --wiki
	$(PYTHON) docs/assets/diagrams/generate_diagrams.py --check
	$(PYTHON) tools/generate-doc-diagrams.py --check
	$(PYTHON) tools/docs/validate_diagrams.py
	$(PYTHON) -m mkdocs build --strict

docs-check:
	$(PYTHON) -m ruff check scripts/docs tests/docs docs/assets/diagrams tools/generate-doc-diagrams.py tools/docs --config langs/python/pyproject.toml
	$(PYTHON) -m ruff format --check scripts/docs tests/docs docs/assets/diagrams tools/generate-doc-diagrams.py tools/docs --config langs/python/pyproject.toml
	$(PYTHON) -m scripts.docs.check_docs
	$(PYTHON) docs/assets/diagrams/generate_diagrams.py --check
	$(PYTHON) tools/generate-doc-diagrams.py --check
	$(PYTHON) tools/docs/validate_diagrams.py
	$(PYTHON) -m pytest tests/docs docs/assets/diagrams/test_generate_diagrams.py tools/tests/test_docs_code_tabs.py -q
	$(PYTHON) -m mkdocs build --strict

docs-number:
	$(PYTHON) -m scripts.docs.number_headings --write

docs-serve:
	$(PYTHON) -m scripts.docs.build_docs --site
	$(PYTHON) -m mkdocs serve

docs-wiki:
	$(PYTHON) -m scripts.docs.build_docs --wiki
	$(PYTHON) -m scripts.docs.push_wiki --check
