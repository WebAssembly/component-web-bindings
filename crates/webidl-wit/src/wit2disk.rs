use std::io::Write;

use anyhow::Result;

use crate::wit;

pub fn emit(w: &mut impl Write, p: &wit::Package) -> Result<()> {
    writeln!(w, "package {};", p.name)?;
    for i in &p.interfaces {
        writeln!(w)?;
        writeln!(w, "interface {} {{", i.name)?;
        writeln!(w, "  // TODO")?;
        writeln!(w, "}}")?;
    }
    writeln!(w)?;

    Ok(())
}
