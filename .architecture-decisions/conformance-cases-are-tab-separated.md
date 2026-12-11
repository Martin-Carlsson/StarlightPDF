# Conformance cases are tab-separated

Each case is one tab-separated line of operation, arguments and expected value, with `#` comment lines, so every binding language parses it in a few lines without a parser dependency; values cannot hold tabs or line breaks. An expected error may follow its code with ` object=N`, ` offset=O`; then every detail the error carries is compared.
