use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

#[pyfunction]
pub fn _generate(py: Python<'_>, options: String) -> PyResult<Bound<'_, PyAny>> {
    let input =
        serde_json::from_str(&options).map_err(|error| PyValueError::new_err(error.to_string()))?;
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        let result = orchest_provider::gen::generate(input)
            .await
            .map_err(super::error::protocol_error)?;
        serde_json::to_string(&result).map_err(|error| PyValueError::new_err(error.to_string()))
    })
}
