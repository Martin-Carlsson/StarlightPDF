# Conformance cases are tab-separated

Each case is one tab-separated line of operation, arguments and expected value, with `#` comment lines, so every binding language parses it in a few lines without a parser dependency; values cannot hold tabs or line breaks. An expected error may follow its code with ` object=N`, ` offset=O`; then every detail the error carries is compared.

The core takes fixed-width integers and a binding its language's own, so only a binding can be given one out of range. A case's integer must fit the core's type for its key and be at most 2^53 - 1, which every runner's language holds exactly; every runner rejects any other as a malformed case. Out of range failing `InvalidArgument` is each binding's own test, as the core's typed API cannot receive such a value.
