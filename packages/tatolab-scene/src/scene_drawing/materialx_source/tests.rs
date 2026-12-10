// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::image_files_of;

#[test]
fn a_documents_image_files_are_named_after_the_fileprefix_in_force_each_once() {
    let folder = tempfile::tempdir().unwrap();
    let document = folder.path().join("parquet.mtlx");
    std::fs::write(
        &document,
        r#"<?xml version="1.0"?>
<materialx version="1.39" fileprefix="./">
  <image name="colour" type="color3">
    <input name="file" type="filename" value="parquet_diff.jpg" />
  </image>
  <nodegraph name="detail" fileprefix="textures/">
    <image name="normal" type="vector3">
      <input name="file" type="filename" value="parquet_nor_gl.jpg" />
      <input name="default" type="vector3" value="0.5, 0.5, 1.0" />
    </image>
  </nodegraph>
  <image name="colour_again" type="color3">
    <input name="file" type="filename" value="parquet_diff.jpg" />
  </image>
  <image name="unset" type="float">
    <input name="file" type="filename" value="" />
  </image>
</materialx>
"#,
    )
    .unwrap();

    assert_eq!(
        image_files_of(&document).unwrap(),
        vec!["./parquet_diff.jpg", "textures/parquet_nor_gl.jpg"]
    );
}

#[test]
fn a_document_that_is_not_xml_is_refused_with_why() {
    let folder = tempfile::tempdir().unwrap();
    let document = folder.path().join("broken.mtlx");
    std::fs::write(&document, "<materialx><image></materialx>").unwrap();
    assert!(image_files_of(&document).is_err());
    assert!(image_files_of(&folder.path().join("absent.mtlx")).is_err());
}
