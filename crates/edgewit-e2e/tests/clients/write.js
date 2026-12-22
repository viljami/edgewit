// Writes 1,000 events to a missing index with opensearch-js's bulk helper.
const { Client } = require("@opensearch-project/opensearch");

const [url, index] = process.argv.slice(2);
const datasource = Array.from({ length: 1000 }, (_, n) => ({ message: `event ${n}`, n }));

new Client({ node: url }).helpers
  .bulk({ datasource, onDocument: () => ({ index: { _index: index } }) })
  .then(({ successful }) => {
    if (successful !== 1000) throw new Error(`${successful} written`);
  })
  .catch((error) => {
    console.error(error);
    process.exit(1);
  });
