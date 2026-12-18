use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct ApiResponse<T, E = T> {
    success: bool,
    data: Option<T>,
    error_data: Option<E>,
    message: Option<String>,
}

impl<T, E> ApiResponse<T, E> {
    /// Creates a successful response, with `data` and no message.
    pub fn success(data: T) -> Self {
        ApiResponse {
            success: true,
            data: Some(data),
            message: None,
            error_data: None,
        }
    }

    /// Creates an error response, with `message` and no data.
    pub fn error(message: &str) -> Self {
        ApiResponse {
            success: false,
            data: None,
            message: Some(message.to_string()),
            error_data: None,
        }
    }
    /// Creates an error response, with no `data`, no `message`, but with arbitrary `error_data`.
    pub fn error_with_data(data: E) -> Self {
        ApiResponse {
            success: false,
            data: None,
            error_data: Some(data),
            message: None,
        }
    }

    /// Returns true if the response was successful.
    pub fn is_success(&self) -> bool {
        self.success
    }

    /// Returns a reference to the error message if present.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Consumes the response, returning the data payload if present.
    pub fn into_data(self) -> Option<T> {
        self.data
    }
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};

    use super::*;

    #[derive(Debug, Deserialize, PartialEq, Serialize)]
    struct Failure {
        code: String,
    }

    fn json_of<T: Serialize>(value: &T) -> Value {
        serde_json::to_value(value).unwrap()
    }

    #[test]
    fn success_sets_data_and_leaves_error_fields_empty() {
        let response = ApiResponse::<i32, Failure>::success(7);

        assert!(response.is_success());
        assert_eq!(response.message(), None);
        assert_eq!(
            json_of(&response),
            json!({
                "success": true,
                "data": 7,
                "error_data": null,
                "message": null,
            })
        );
        assert_eq!(response.into_data(), Some(7));
    }

    #[test]
    fn error_keeps_the_message_and_leaves_both_payloads_empty() {
        let blank = ApiResponse::<i32, Failure>::error("");
        assert!(!blank.is_success());
        assert_eq!(blank.message(), Some(""));
        assert_eq!(blank.into_data(), None);
        assert_eq!(
            json_of(&ApiResponse::<i32, Failure>::error("")),
            json!({
                "success": false,
                "data": null,
                "error_data": null,
                "message": "",
            })
        );

        let spaced = ApiResponse::<i32, Failure>::error("  disk full  ");
        assert_eq!(spaced.message(), Some("  disk full  "));
        assert_eq!(json_of(&spaced)["message"], "  disk full  ");
        assert!(json_of(&spaced)["data"].is_null());
        assert!(json_of(&spaced)["error_data"].is_null());
        assert_eq!(spaced.into_data(), None);
    }

    #[test]
    fn error_with_data_keeps_the_structured_payload_out_of_data() {
        let response = ApiResponse::<String, Failure>::error_with_data(Failure {
            code: "force_push_required".to_string(),
        });

        assert!(!response.is_success());
        assert_eq!(response.message(), None);
        let wire = json_of(&response);
        assert_eq!(
            wire,
            json!({
                "success": false,
                "data": null,
                "error_data": {"code": "force_push_required"},
                "message": null,
            })
        );

        let back: ApiResponse<String, Failure> = serde_json::from_value(wire).unwrap();
        assert!(!back.is_success());
        assert_eq!(back.message(), None);
        assert_eq!(back.into_data(), None);
        assert_eq!(response.into_data(), None);
    }

    #[test]
    fn success_stays_true_when_the_payload_looks_empty() {
        let unit = ApiResponse::<(), Failure>::success(());
        assert!(unit.is_success());
        assert_eq!(unit.message(), None);
        assert_eq!(
            json_of(&unit),
            json!({
                "success": true,
                "data": null,
                "error_data": null,
                "message": null,
            })
        );
        assert_eq!(unit.into_data(), Some(()));

        let flag = ApiResponse::<bool, ()>::success(false);
        assert!(flag.is_success());
        assert_eq!(json_of(&flag)["success"], true);
        assert_eq!(json_of(&flag)["data"], false);
        assert_eq!(flag.into_data(), Some(false));

        let empty = ApiResponse::<String, ()>::success(String::new());
        assert!(empty.is_success());
        assert_eq!(json_of(&empty)["data"], "");
        assert_eq!(empty.into_data().as_deref(), Some(""));

        let absent = ApiResponse::<Option<String>, ()>::success(None);
        assert!(absent.is_success());
        assert!(json_of(&absent)["data"].is_null());
        assert_eq!(absent.into_data(), Some(None));

        let failed = ApiResponse::<Option<String>, ()>::error("missing");
        assert!(!failed.is_success());
        assert!(json_of(&failed)["data"].is_null());
        assert_eq!(failed.message(), Some("missing"));
        assert_eq!(failed.into_data(), None);
    }

    #[test]
    fn success_must_be_a_boolean_and_omitted_fields_stay_empty() {
        let parsed: ApiResponse<i32, i32> =
            serde_json::from_str(r#"{"success":true,"data":1,"error_data":null,"message":null}"#)
                .unwrap();
        assert!(parsed.is_success());
        assert_eq!(parsed.message(), None);
        assert_eq!(parsed.into_data(), Some(1));

        // Option fields are absent, not defaulted to a payload. Serde treats a
        // missing Option as None, so a partial body must not invent data.
        let omitted: ApiResponse<i32, Failure> =
            serde_json::from_str(r#"{"success":true}"#).unwrap();
        assert!(omitted.is_success());
        assert_eq!(omitted.message(), None);
        assert_eq!(
            json_of(&omitted),
            json!({
                "success": true,
                "data": null,
                "error_data": null,
                "message": null,
            })
        );
        assert_eq!(omitted.into_data(), None);

        let message_only: ApiResponse<i32, Failure> =
            serde_json::from_str(r#"{"success":false,"message":"nope"}"#).unwrap();
        assert!(!message_only.is_success());
        assert_eq!(message_only.message(), Some("nope"));
        assert!(json_of(&message_only)["data"].is_null());
        assert!(json_of(&message_only)["error_data"].is_null());
        assert_eq!(message_only.into_data(), None);

        let structured: ApiResponse<i32, Failure> = serde_json::from_str(
            r#"{"success":false,"error_data":{"code":"force_push_required"}}"#,
        )
        .unwrap();
        assert!(!structured.is_success());
        assert_eq!(structured.message(), None);
        assert_eq!(
            json_of(&structured)["error_data"],
            json!({"code": "force_push_required"})
        );
        assert_eq!(structured.into_data(), None);

        let null_number: ApiResponse<i32, ()> =
            serde_json::from_str(r#"{"success":true,"data":null}"#).unwrap();
        assert!(null_number.is_success());
        assert_eq!(null_number.into_data(), None);

        for body in [
            r#"{"data":1,"error_data":null,"message":null}"#,
            r#"{"success":null,"data":1,"error_data":null,"message":null}"#,
            r#"{"success":"true","data":1,"error_data":null,"message":null}"#,
            r#"{"success":1,"data":1,"error_data":null,"message":null}"#,
            r#"{"success":true,"data":"1","error_data":null,"message":null}"#,
            r#"{"success":false,"message":1}"#,
            r#"{"success":false,"error_data":"force_push_required"}"#,
        ] {
            let parsed = serde_json::from_str::<ApiResponse<i32, Failure>>(body);
            assert!(parsed.is_err(), "accepted {body}");
        }
    }
}
