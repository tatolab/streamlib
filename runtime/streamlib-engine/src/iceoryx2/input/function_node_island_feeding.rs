// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::Arc;

use crate::core::context::project_time_now_ns_on;
use crate::core::execution::continuous_schedule::beat_tick_a_run_reads_up_to;
use crate::core::graph::cast_exposed_name_to_url_safe;
use crate::core::graph::input_values::the_control_value_of_a_pin;
use crate::iceoryx2::function_node_island_input_port::{
    FunctionNodeIslandEvaluatedAtEachRead, InputPortFedByAFunctionNodeIsland,
    PinValueReadByAnUnlinkedInputPort,
};
use crate::iceoryx2::read_mode::ReadMode;

use super::{InputMailboxes, InputMailboxesInner};

impl InputMailboxes {
    /// Whether a function node island feeds `port`, evaluated at each read in place of a
    /// mailbox.
    pub(crate) fn is_fed_by_a_function_node_island(&self, port: &str) -> bool {
        match (self.host_inner(), cast_exposed_name_to_url_safe(port)) {
            (Some(inner), Ok(port)) => inner.function_node_island_feeding(&port).is_some(),
            _ => false,
        }
    }
}

impl InputMailboxesInner {
    /// Feed `port` from `island`, evaluated at each read of the port in place
    /// of a mailbox; an island already feeding `port` is replaced, and the
    /// port's sample positions carry on from it.
    pub fn feed_an_input_port_from_a_function_node_island(
        &self,
        port: &str,
        island: Arc<dyn FunctionNodeIslandEvaluatedAtEachRead>,
    ) {
        let mut input_ports_fed_by_function_node_islands =
            self.input_ports_fed_by_function_node_islands.write();
        let island_port = match input_ports_fed_by_function_node_islands.get(port) {
            Some(island_port_it_replaces) => {
                InputPortFedByAFunctionNodeIsland::evaluated_by_in_place_of(
                    island,
                    island_port_it_replaces,
                )
            }
            None => InputPortFedByAFunctionNodeIsland::evaluated_by(island),
        };
        input_ports_fed_by_function_node_islands.insert(port.to_string(), Arc::new(island_port));
    }

    /// Stop feeding `port` from the island feeding it; whether one did.
    pub fn stop_feeding_an_input_port_from_a_function_node_island(&self, port: &str) -> bool {
        self.input_ports_fed_by_function_node_islands
            .write()
            .remove(port)
            .is_some()
    }

    /// The function node the island feeding `port` runs as Python, which a
    /// read without the Python interpreter's lock cannot call; `None` when no
    /// island feeds `port` or its every node runs as native code.
    pub fn the_function_node_run_as_python_by_the_island_feeding(
        &self,
        port: &str,
    ) -> Option<String> {
        self.function_node_island_feeding(port)
            .and_then(|island_port| {
                island_port
                    .the_first_function_node_it_runs_as_python()
                    .map(str::to_string)
            })
    }

    pub(super) fn function_node_island_feeding(
        &self,
        port: &str,
    ) -> Option<Arc<InputPortFedByAFunctionNodeIsland>> {
        self.input_ports_fed_by_function_node_islands
            .read()
            .get(port)
            .cloned()
    }

    /// The newest tick of the project's beat a message `island_port` hands on
    /// may have been written on for the read in progress: the tick a follower's
    /// run, a continuous run on the ticks of device frames, or one on the timer
    /// of a beat its clock names a source of, is on, when the island reads a
    /// reader input port `newest`, as such a port's own read is capped there. `None` outside such a run, and for
    /// an island whose every reader input port is read in order, since a read in
    /// order takes each message whatever tick wrote it.
    pub(super) fn newest_beat_tick_a_message_handed_on_by_the_island_may_carry(
        &self,
        island_port: &InputPortFedByAFunctionNodeIsland,
    ) -> Option<i64> {
        let newest_beat_tick = beat_tick_a_run_reads_up_to()?;
        let ports = self.ports.lock();
        island_port
            .the_reader_input_ports_its_links_from_outside_it_arrive_at()
            .iter()
            .any(|reader_input_port| {
                ports.get(reader_input_port).is_some_and(|port_config| {
                    port_config.mailbox.read_mode() == ReadMode::SkipToLatest
                })
            })
            .then_some(newest_beat_tick)
    }

    /// Read each port of `pin_values` as its pin value while no link feeds
    /// it, at the time `project_clock_now_ns` gives, in place of the pin values
    /// read before; a port left out reads only its links again. A port kept
    /// counts its reads on from where it was.
    pub fn read_each_unlinked_input_port_as_its_pin_value(
        &self,
        pin_values: HashMap<String, f64>,
        project_clock_now_ns: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) {
        let mut input_ports_read_as_their_pin_value = self
            .input_ports_read_as_their_pin_value_while_unlinked
            .write();
        let pinned_ports = pin_values
            .into_iter()
            .map(|(port, pin_value)| {
                let pin_value: Arc<dyn FunctionNodeIslandEvaluatedAtEachRead> =
                    Arc::new(PinValueReadByAnUnlinkedInputPort::read_at_the_time_of(
                        pin_value,
                        Arc::clone(&project_clock_now_ns),
                    ));
                let pinned_port = match input_ports_read_as_their_pin_value.get(&port) {
                    Some(pinned_port_it_replaces) => {
                        InputPortFedByAFunctionNodeIsland::evaluated_by_in_place_of(
                            pin_value,
                            pinned_port_it_replaces,
                        )
                    }
                    None => InputPortFedByAFunctionNodeIsland::evaluated_by(pin_value),
                };
                (port, Arc::new(pinned_port))
            })
            .collect();
        *input_ports_read_as_their_pin_value = pinned_ports;
    }

    /// Read each input of `input_values` that holds a number or a bool as that number, 1 or 0
    /// for a bool, while no link feeds it, stamped with project time at each read, in place of
    /// the values read before; each is held at its port's cast name, which every read looks up.
    /// An input left out, holding a value of another kind, or whose name casts to nothing,
    /// reads only its links again. An input holding a bundle's members is kept for the links
    /// ending at its members, each member no link has carried reading the value it holds.
    pub fn read_each_unlinked_input_as_its_value(
        &self,
        input_values: &serde_json::Map<String, serde_json::Value>,
    ) {
        *self.bundle_values_set_on_its_inputs.write() = input_values
            .iter()
            .filter_map(|(input, value)| {
                let members = value.as_object()?.clone();
                let port = cast_exposed_name_to_url_safe(input).ok()?.into_owned();
                Some((port, members))
            })
            .collect();
        let numbers = input_values
            .iter()
            .filter_map(|(input, value)| {
                let number = the_control_value_of_a_pin(value)?;
                let port = cast_exposed_name_to_url_safe(input).ok()?.into_owned();
                Some((port, number))
            })
            .collect();
        let project_clock = Arc::clone(&self.project_clock);
        self.read_each_unlinked_input_port_as_its_pin_value(
            numbers,
            Arc::new(move || project_time_now_ns_on(project_clock.get().map(Arc::as_ref))),
        );
    }

    /// Whether a link feeds `port`.
    pub(super) fn is_fed_by_a_link(&self, port: &str) -> bool {
        self.inbound_link_subscribers_and_listener
            .lock()
            .bound_to_local_port(port)
            .next()
            .is_some()
    }

    /// The pin value `port` reads, when one is set on it and no link feeds it.
    pub(super) fn pin_value_read_by_an_unlinked(
        &self,
        port: &str,
    ) -> Option<Arc<InputPortFedByAFunctionNodeIsland>> {
        let pinned_port = self
            .input_ports_read_as_their_pin_value_while_unlinked
            .read()
            .get(port)
            .cloned()?;
        (!self.is_fed_by_a_link(port)).then_some(pinned_port)
    }
}
