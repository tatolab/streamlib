// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

// Connects to the local API socket named by argv[2], reads `graph` of the comp named by
// argv[3] and of every loaded stream through the client, which checks each answer against the
// contract as it reads it, and prints one JSON line, a wide integer as written: each answer, and
// each key either answer carries that the contract does not state.

import { TatolabRuntimeClient, controlContractIssues, controlMessageText } from "../index.js";

const [socketPath, comp] = process.argv.slice(2);
const client = await TatolabRuntimeClient.connect({ socketPath, clientName: "graph answer guard" });
try {
  const oneProject = await client.graph({ comp });
  const everyProject = await client.graph({});
  process.stdout.write(
    `${controlMessageText({
      one_project: oneProject,
      every_project: everyProject,
      keys_the_contract_does_not_state: [
        ...controlContractIssues("GraphOnTheWire", oneProject, "sent"),
        ...controlContractIssues("MachineWideGraphOnTheWire", everyProject, "sent"),
      ],
    })}\n`,
  );
} finally {
  await client.close();
}
