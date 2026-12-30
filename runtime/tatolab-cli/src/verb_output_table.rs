// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The table `projects` and `recordings` print.

/// `table_rows` one line each, every column but the last padded to its widest cell and two
/// spaces apart.
pub(crate) fn rendered_padded_table(table_rows: &[impl AsRef<[String]>]) -> String {
    let columns = table_rows.first().map_or(0, |row| row.as_ref().len());
    let column_widths: Vec<usize> = (0..columns)
        .map(|column_index| {
            table_rows
                .iter()
                .filter_map(|table_row| table_row.as_ref().get(column_index))
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or_default()
        })
        .collect();
    table_rows
        .iter()
        .map(|table_row| {
            let mut line = String::new();
            for (column_index, cell) in table_row.as_ref().iter().enumerate() {
                if column_index + 1 == columns {
                    line.push_str(cell);
                } else {
                    let width = column_widths.get(column_index).copied().unwrap_or_default();
                    line.push_str(&format!("{cell:<width$}  "));
                }
            }
            format!("{}\n", line.trim_end())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_column_but_the_last_is_padded_to_its_widest_cell() {
        let rows = [
            ["NAME", "STATE", "PROJECT"].map(str::to_owned),
            ["camera", "failed", "/srv/cam"].map(str::to_owned),
            ["a", "", ""].map(str::to_owned),
        ];
        assert_eq!(
            rendered_padded_table(&rows),
            "NAME    STATE   PROJECT\ncamera  failed  /srv/cam\na\n"
        );
    }
}
