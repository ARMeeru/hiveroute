name: Pull request
about: Submit a change to HiveRoute
labels: []
body:
  - type: textarea
    id: summary
    attributes:
      label: Summary
      description: What changed and why. Link issues (Closes #...).
    validations:
      required: true
  - type: textarea
    id: tests
    attributes:
      label: Tests
      description: List commands run and their results; state what was NOT tested.
    validations:
      required: true
  - type: checkboxes
    id: checks
    attributes:
      label: Checklist
      options:
        - label: Tests were written first (TDD) where applicable
          required: false
        - label: No secrets, credentials or user data are included
          required: true
        - label: Docs / DECISIONS / THIRD_PARTY_NOTICES updated if needed
          required: false
