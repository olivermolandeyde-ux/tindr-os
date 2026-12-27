// SPDX-License-Identifier: Apache-2.0
// Runs a test script in Node as a page would, to make the `.txt` beside it:
// TZ=Europe/Oslo node oracle.cjs lists.js > lists.txt
const fs = require('fs');
require('vm').runInThisContext(fs.readFileSync(process.argv[2], 'utf8'), process.argv[2]);
